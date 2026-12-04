//! Embeds the QML, Meridian, fonts and brand art as one Qt resource.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A source directory, its resource prefix and which files it contributes.
type ResourceGroup = (PathBuf, &'static str, fn(&Path) -> bool);

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let root = manifest
        .join("../../..")
        .canonicalize()
        .expect("repository root");
    let version = fs::read_to_string(root.join("VERSION")).expect("VERSION");
    let mut lines = version.lines();
    let marketing = lines.next().unwrap_or("0.0.0").trim().to_owned();
    let build = lines.next().unwrap_or("0").trim().to_owned();
    println!("cargo:rustc-env=PROCESSLAMA_VERSION={marketing}");
    println!("cargo:rustc-env=PROCESSLAMA_BUILD={build}");
    println!("cargo:rerun-if-changed={}", root.join("VERSION").display());
    println!("cargo:rerun-if-env-changed=PROCESSLAMA_RELEASE_CHANNEL");

    let groups: Vec<ResourceGroup> = vec![
        (root.join("qml/ProcessLama"), "ProcessLama", |_| true),
        (root.join("qml/Meridian"), "Meridian", |_| true),
        (root.join("assets/fonts/geist"), "ProcessLama/fonts", |p| {
            p.extension().is_some_and(|e| e == "ttf")
        }),
        (root.join("resources/brand"), "ProcessLama/brand", |p| {
            p.extension().is_some_and(|e| e == "svg" || e == "png")
        }),
    ];
    let mut document = String::from("<RCC>\n  <qresource prefix=\"/\">\n");
    for (directory, alias_root, keep) in &groups {
        println!("cargo:rerun-if-changed={}", directory.display());
        let mut files = Vec::new();
        collect(directory, &mut files);
        files.sort();
        for file in files.into_iter().filter(|f| keep(f)) {
            println!("cargo:rerun-if-changed={}", file.display());
            let relative = file
                .strip_prefix(directory)
                .expect("inside its root")
                .to_string_lossy()
                .replace('\\', "/");
            document.push_str(&format!(
                "    <file alias=\"{}/{}\">{}</file>\n",
                escape(alias_root),
                escape(&relative),
                escape(&file.to_string_lossy())
            ));
        }
    }
    document.push_str("  </qresource>\n</RCC>\n");
    let out = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
    let qrc = out.join("processlama.qrc");
    fs::write(&qrc, document).expect("write qrc");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        build_desktop_file_shim(&manifest);
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        build_windows_resource(&root, &out, &marketing, &build);
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // Qt frameworks are linked by @rpath: the app bundle's Frameworks
        // folder, and Qt's own for development runs (packaging removes it).
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
        if let Some(libs) = qt_query("QT_INSTALL_LIBS") {
            println!("cargo:rustc-link-arg=-Wl,-rpath,{libs}");
        }
    }

    let rcc =
        find_rcc().expect("Qt rcc was not found; set RCC or install the Qt 6 development tools");
    let status = Command::new(&rcc)
        .args(["-binary", "-o"])
        .arg(out.join("processlama.rcc"))
        .arg(&qrc)
        .status()
        .expect("start rcc");
    assert!(status.success(), "rcc failed");
}

fn collect(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, files);
        } else {
            files.push(path);
        }
    }
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn find_rcc() -> Option<PathBuf> {
    if let Some(configured) = env::var_os("RCC") {
        return Some(PathBuf::from(configured));
    }
    let exe = if cfg!(windows) { "rcc.exe" } else { "rcc" };
    let configured = env::var("QMAKE").ok();
    println!("cargo:rerun-if-env-changed=QMAKE");
    for qmake in configured
        .iter()
        .map(String::as_str)
        .chain(["qmake6", "qmake"])
    {
        for key in [
            "QT_HOST_LIBEXECS",
            "QT_HOST_BINS",
            "QT_INSTALL_LIBEXECS",
            "QT_INSTALL_BINS",
        ] {
            if let Ok(output) = Command::new(qmake).args(["-query", key]).output()
                && output.status.success()
            {
                let candidate =
                    PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()).join(exe);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Compiles the QGuiApplication::setDesktopFileName shim against Qt's headers.
fn build_desktop_file_shim(manifest: &Path) {
    let source = manifest.join("src/native/desktop_file.cpp");
    println!("cargo:rerun-if-changed={}", source.display());
    let headers = qt_query("QT_INSTALL_HEADERS").expect("qmake -query QT_INSTALL_HEADERS");
    let headers = PathBuf::from(headers);
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .flag_if_supported("-fPIC")
        .include(&headers)
        .include(headers.join("QtCore"))
        .include(headers.join("QtGui"))
        .file(&source)
        .compile("processlama_desktop_file");
}

/// Embeds the icon and version information into processlama.exe. Qt's Windows
/// platform plugin loads the window class icon from the resource named
/// `IDI_ICON1`, so that name gives the title bar and taskbar the app icon as
/// well as Explorer and shortcuts.
fn build_windows_resource(root: &Path, out: &Path, marketing: &str, build: &str) {
    let icon = root.join("packaging/windows/app_icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-env-changed=RC");
    let mut numbers = marketing
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<u16>().unwrap_or(0));
    let (major, minor, patch) = (
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
    );
    let build: u16 = build.parse().unwrap_or(0);
    // Numeric VS_VERSION_INFO (1), VOS__WINDOWS32 (0x4) and VFT_APP (0x1): no
    // <winver.h>, whose include path only a developer environment sets.
    let script = format!(
        r#"IDI_ICON1 ICON "{icon}"
1 VERSIONINFO
 FILEVERSION {major},{minor},{patch},{build}
 PRODUCTVERSION {major},{minor},{patch},{build}
 FILEOS 0x4
 FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "devmil\0"
      VALUE "FileDescription", "ProcessLama\0"
      VALUE "FileVersion", "{marketing}\0"
      VALUE "InternalName", "processlama\0"
      VALUE "OriginalFilename", "processlama.exe\0"
      VALUE "ProductName", "ProcessLama\0"
      VALUE "ProductVersion", "{marketing}\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = icon.display().to_string().replace('\\', "/"),
    );
    let rc = out.join("processlama.rc");
    fs::write(&rc, script).expect("write processlama.rc");
    let res = out.join("processlama.res");
    let compiler = find_resource_compiler();
    let status = Command::new(&compiler)
        .arg("/nologo")
        .arg(format!("/fo{}", res.display()))
        .arg(&rc)
        .status()
        .unwrap_or_else(|error| panic!("start {}: {error}", compiler.display()));
    assert!(status.success(), "the Windows resource compiler failed");
    println!("cargo:rustc-link-arg-bin=processlama={}", res.display());
}

/// `RC`, then `rc.exe` from a developer environment's PATH, then the newest
/// Windows 10/11 SDK, so a plain `cargo build` works outside VsDevCmd too.
fn find_resource_compiler() -> PathBuf {
    if let Some(configured) = env::var_os("RC") {
        return PathBuf::from(configured);
    }
    let on_path = env::var_os("PATH").and_then(|path| {
        env::split_paths(&path)
            .map(|directory| directory.join("rc.exe"))
            .find(|candidate| candidate.is_file())
    });
    if let Some(found) = on_path {
        return found;
    }
    let kits = env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"))
        .join(r"Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(&kits)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join(r"x64\rc.exe"))
        .filter(|candidate| candidate.is_file())
        .collect();
    versions.sort_by_key(|candidate| sdk_version(candidate));
    versions.pop().unwrap_or_else(|| {
        panic!(
            "rc.exe was not found; install the Windows SDK, run from a Visual Studio developer \
             environment or set RC"
        )
    })
}

/// The numeric SDK version of `...\bin\<version>\x64\rc.exe`, for picking the newest.
fn sdk_version(rc: &Path) -> Vec<u32> {
    rc.parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .map(|name| {
            name.to_string_lossy()
                .split('.')
                .map(|part| part.parse().unwrap_or(0))
                .collect()
        })
        .unwrap_or_default()
}

fn qt_query(key: &str) -> Option<String> {
    let configured = env::var("QMAKE").ok();
    for qmake in configured
        .iter()
        .map(String::as_str)
        .chain(["qmake6", "qmake"])
    {
        if let Ok(output) = Command::new(qmake).args(["-query", key]).output()
            && output.status.success()
        {
            return Some(String::from_utf8_lossy(&output.stdout).trim().to_owned());
        }
    }
    None
}
