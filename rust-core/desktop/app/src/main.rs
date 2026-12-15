//! ProcessLama's composition root: builds the core over its adapters, the Qt
//! objects and the QML window, and owns every lifetime until exit.

// A GUI executable on Windows: no console window opens with it or keeps it alive.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod hooks;

use hooks::PlatformHooks;
use processlama_application::{AppCore, CorePorts, InstalledVersion, diagnostics};
use processlama_domain::ReleaseChannel;
use processlama_infra_local::{
    LocalTelemetryAdapter, configure_icon_cache, local_operating_system,
};
use processlama_infra_platform::{LinuxNetworkService, PortalFileChooser, ReleaseUpdateChecker};
use processlama_infra_remote::SshConnector;
use processlama_infra_storage::{
    FileIconCache, FileSettingsStore, FileSnapshotStore, application_support_dir,
};
use processlama_qt::{
    AppState, Driver, Inbox, ProcessTreeModel, Pump, SystemClock, TimerThread, WorkerPool,
};
use qtbridge::qtbridge_type_lib::QVariant;
use qtbridge::{QApp, QObjectHolder};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

static RESOURCES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/processlama.rcc"));

const VERSION: &str = env!("PROCESSLAMA_VERSION");
const BUILD: &str = env!("PROCESSLAMA_BUILD");

/// The Qt application name: on Linux it is the Wayland app id and must match
/// the desktop entry.
const APPLICATION_NAME: &str = if cfg!(target_os = "linux") {
    "de.devmil.processlama"
} else {
    "ProcessLama"
};

fn default_release_channel() -> ReleaseChannel {
    match option_env!("PROCESSLAMA_RELEASE_CHANNEL") {
        Some(channel) => ReleaseChannel::parse(channel),
        None => ReleaseChannel::Stable,
    }
}

fn os_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

/// The license documents the About dialog lists, by package.
fn license_packages() -> Value {
    let root = |name: &str, text: &str| json!({"name": name, "licenses": [text]});
    Value::Array(vec![
        root("ProcessLama", include_str!("../../../../LICENSE")),
        root(
            "ProcessLama notices",
            include_str!("../../../../LICENSES/NOTICE.txt"),
        ),
        root(
            "ProcessLama network eBPF program",
            include_str!("../../../../LICENSES/GPL-2.0-only.txt"),
        ),
        root(
            "libbpf",
            include_str!("../../../../LICENSES/libbpf-BSD-2-Clause.txt"),
        ),
        root(
            "libbpf-rs",
            include_str!("../../../../LICENSES/libbpf-rs-BSD-2-Clause.txt"),
        ),
        root(
            "Geist",
            include_str!("../../../../LICENSES/Geist-OFL-1.1.txt"),
        ),
        json!({"name": "Qt", "licenses": [
            include_str!("../../../../LICENSES/QT-NOTICE.md"),
            include_str!("../../../../LICENSES/LGPL-3.0.txt"),
            include_str!("../../../../LICENSES/GPL-3.0.txt"),
        ]}),
        root(
            "Rust production dependencies",
            include_str!("../../../../LICENSES/RUST-DEPENDENCIES.md"),
        ),
    ])
}

/// A snapshot document passed on the command line opens at startup.
fn startup_snapshot() -> Option<String> {
    std::env::args()
        .skip(1)
        .find(|argument| !argument.starts_with('-') && argument.ends_with(".json"))
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn processlama_set_desktop_file_name(name: *const std::ffi::c_char);
    fn processlama_present_without_swap_wait();
}

/// The Wayland app id and X11 class, matching the desktop entry.
fn set_desktop_file_name() {
    #[cfg(target_os = "linux")]
    {
        let name = c"de.devmil.processlama";
        // SAFETY: a static NUL-terminated string; the setter copies it.
        unsafe { processlama_set_desktop_file_name(name.as_ptr()) };
    }
}

/// Whether Qt Quick should use the `basic` render loop without a blocking swap:
/// only on a Wayland session whose Qt platform is Wayland (unset or `wayland*`
/// first in `QT_QPA_PLATFORM`), and only when the user did not choose a render
/// loop with `QSG_RENDER_LOOP`.
#[cfg(any(target_os = "linux", test))]
fn wants_wayland_basic_render_loop(
    wayland_display: Option<&std::ffi::OsStr>,
    qpa_platform: Option<&std::ffi::OsStr>,
    render_loop: Option<&std::ffi::OsStr>,
) -> bool {
    let set = |value: Option<&std::ffi::OsStr>| value.is_some_and(|value| !value.is_empty());
    let wayland_platform = match qpa_platform.filter(|value| !value.is_empty()) {
        None => true,
        Some(value) => value
            .to_string_lossy()
            .split(';')
            .next()
            .is_some_and(|first| first.trim().starts_with("wayland")),
    };
    set(wayland_display) && wayland_platform && !set(render_loop)
}

/// On Wayland, Qt Quick's default `threaded` render loop answers each
/// interactive-resize configure about three display frames late (about 25 new
/// sizes a second), and compositors such as Hyprland draw the border at the new
/// size at once, so the content looks cut off or gapped while resizing. The
/// `basic` loop renders on the GUI thread and commits each new size in the same
/// event, and presenting without a blocking swap shows it without waiting a
/// vsync. Must run first in `main`, before any thread or window exists.
#[cfg(target_os = "linux")]
fn prefer_wayland_basic_render_loop() {
    if wants_wayland_basic_render_loop(
        std::env::var_os("WAYLAND_DISPLAY").as_deref(),
        std::env::var_os("QT_QPA_PLATFORM").as_deref(),
        std::env::var_os("QSG_RENDER_LOOP").as_deref(),
    ) {
        // SAFETY: runs first in main, before any thread exists.
        unsafe { std::env::set_var("QSG_RENDER_LOOP", "basic") };
        // SAFETY: sets Qt's default surface format before any window exists.
        unsafe { processlama_present_without_swap_wait() };
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    prefer_wayland_basic_render_loop();
    diagnostics::info("process_start");
    set_desktop_file_name();
    let mut application = QApp::new();
    application.application_name(APPLICATION_NAME);
    assert!(
        qtbridge::qresource::register_bytes(RESOURCES),
        "failed to register the embedded QML resource"
    );

    let support = application_support_dir();
    configure_icon_cache(Some(std::env::temp_dir().join("processlama/process-icons")));

    let inbox = Inbox::new();
    let clock = SystemClock::new();
    let workers = WorkerPool::new(4);
    let language = sys_locale::get_locale()
        .map(|locale| locale.split(['-', '_']).next().unwrap_or("en").to_owned())
        .unwrap_or_else(|| "en".to_owned());
    let installed = InstalledVersion {
        version: VERSION.to_owned(),
        build: BUILD.parse().unwrap_or(0),
    };
    let ports = CorePorts {
        sink: inbox.clone(),
        executor: workers.clone(),
        clock: clock.clone(),
        local: Box::new(LocalTelemetryAdapter::new(inbox.clone())),
        local_os: local_operating_system(),
        snapshots: Arc::new(FileSnapshotStore::new(&support)),
        settings: Arc::new(FileSettingsStore::open(
            support.clone(),
            &language,
            default_release_channel(),
        )),
        updates: Arc::new(ReleaseUpdateChecker::new(
            installed,
            std::env::var("PROCESSLAMA_RELEASE_MANIFEST_URL").ok(),
        )),
        network: Arc::new(LinuxNetworkService),
        remote: Arc::new(SshConnector::new()),
        icon_cache: Arc::new(FileIconCache::open(support.join("remote-icons/v1"))),
        file_chooser: Arc::new(PortalFileChooser),
    };
    let core = AppCore::new(ports);

    let state = Rc::new(RefCell::new(AppState::default()));
    AppState::attach_qobject(&state);
    state.borrow_mut().set_inbox(inbox.clone());
    if let Some(path) = startup_snapshot() {
        state.borrow_mut().startup_snapshot = path;
    }
    let model = Rc::new(RefCell::new(ProcessTreeModel::default()));
    ProcessTreeModel::attach_qobject(&model);
    let platform = json!({
        "os": os_name(),
        "version": VERSION,
        "build": BUILD,
        "hyprland": std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some(),
    });
    let timers = TimerThread::start(inbox.clone());
    let driver = Rc::new(RefCell::new(Driver::new(
        core,
        inbox.clone(),
        clock,
        timers,
        Rc::clone(&state),
        Rc::clone(&model),
        platform,
    )));
    let pump = Rc::new(RefCell::new(Pump::default()));
    Pump::attach_qobject(&pump);
    pump.borrow_mut().driver = Some(Rc::clone(&driver));
    driver.borrow_mut().pump();
    inbox.bind(pump.borrow().get_qml_method_invoker());

    let hooks = Rc::new(RefCell::new(PlatformHooks::default()));
    PlatformHooks::attach_qobject(&hooks);

    // PROCESSLAMA_QML_DIR loads the QML from a checkout instead of the
    // embedded resource, for iterating on the UI without rebuilding.
    let (import_path, main_qml) = match std::env::var("PROCESSLAMA_QML_DIR") {
        Ok(dir) if !dir.is_empty() => {
            let dir = std::path::Path::new(&dir)
                .canonicalize()
                .unwrap_or_else(|_| dir.clone().into());
            (
                dir.display().to_string(),
                format!("file://{}/ProcessLama/Main.qml", dir.display()),
            )
        }
        _ => ("qrc:/".to_owned(), "qrc:/ProcessLama/Main.qml".to_owned()),
    };
    let properties = vec![
        ("app", state.borrow().as_qvariant()),
        ("treeModel", model.borrow().as_qvariant()),
        ("hooks", hooks.borrow().as_qvariant()),
        (
            "licensePackages",
            QVariant::from(license_packages().to_string()),
        ),
    ];
    let exit_code = application
        .add_import_path(&import_path)
        .with_initial_properties(&properties)
        .load_qml_from_file(&main_qml)
        .run();

    {
        let mut driver = driver.borrow_mut();
        driver.core.dispose();
        driver.timers.stop();
    }
    // Close the QML engine while the context objects are still alive.
    drop(application);
    workers.shutdown();
    drop(pump);
    drop(hooks);
    if exit_code != 0 {
        std::process::exit(exit_code);
    }
}

#[cfg(test)]
mod tests {
    use super::wants_wayland_basic_render_loop;
    use std::ffi::OsStr;

    fn wants(display: Option<&str>, platform: Option<&str>, render_loop: Option<&str>) -> bool {
        wants_wayland_basic_render_loop(
            display.map(OsStr::new),
            platform.map(OsStr::new),
            render_loop.map(OsStr::new),
        )
    }

    #[test]
    fn wayland_sessions_use_the_basic_loop() {
        assert!(wants(Some("wayland-1"), None, None));
        assert!(wants(Some("wayland-1"), Some(""), Some("")));
        assert!(wants(Some("wayland-1"), Some("wayland"), None));
        assert!(wants(Some("wayland-1"), Some("wayland-egl"), None));
        assert!(wants(Some("wayland-1"), Some("wayland;xcb"), None));
    }

    #[test]
    fn other_platforms_and_user_choices_are_left_alone() {
        assert!(!wants(None, None, None));
        assert!(!wants(Some(""), None, None));
        assert!(!wants(Some("wayland-1"), Some("xcb"), None));
        assert!(!wants(Some("wayland-1"), Some("xcb;wayland"), None));
        assert!(!wants(Some("wayland-1"), Some("offscreen"), None));
        assert!(!wants(Some("wayland-1"), Some("minimal"), None));
        assert!(!wants(Some("wayland-1"), None, Some("threaded")));
        assert!(!wants(Some("wayland-1"), None, Some("basic")));
    }
}
