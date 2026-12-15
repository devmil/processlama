//! The desktop file chooser.
//!
//! On Linux every picker is the XDG desktop portal's
//! `org.freedesktop.portal.FileChooser`, called directly over D-Bus. Qt Quick
//! Dialogs shows a native chooser there only when the session's Qt platform
//! theme provides one, which the bundled Qt runtime usually cannot load, so it
//! would fall back to Qt's own QML chooser. macOS and Windows keep Qt's native
//! dialogs: [`PortalFileChooser::is_supported`] is false there.
//!
//! Each request runs on its own thread (a chooser stays open as long as the
//! user wants) and reports exactly one outcome. Paths and URIs are never
//! logged.

use processlama_application::{CancelToken, FileChooser, FileChooserOutcome, FileChooserRequest};

#[derive(Clone, Copy, Debug, Default)]
pub struct PortalFileChooser;

impl FileChooser for PortalFileChooser {
    fn is_supported(&self) -> bool {
        cfg!(target_os = "linux")
    }

    fn start(
        &self,
        request: FileChooserRequest,
        cancel: CancelToken,
        done: Box<dyn FnOnce(FileChooserOutcome) + Send>,
    ) {
        #[cfg(target_os = "linux")]
        portal::spawn(request, cancel, done, portal::session);
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (request, cancel);
            done(FileChooserOutcome::Unavailable);
        }
    }
}

/// Turns a portal `file://` URI into a local path. Remote hosts, relative
/// paths, queries, fragments, malformed escapes, NUL and non-UTF-8 names are
/// rejected.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn path_from_file_uri(uri: &str) -> Option<String> {
    const MAX_URI_BYTES: usize = 32 * 1024;
    if uri.len() > MAX_URI_BYTES {
        return None;
    }
    let encoded = uri.strip_prefix("file://")?;
    // `file://localhost/...` names the same file as `file:///...`.
    let encoded = encoded.strip_prefix("localhost").unwrap_or(encoded);
    if !encoded.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut input = encoded.bytes();
    while let Some(byte) = input.next() {
        match byte {
            b'%' => {
                let high = input.next().and_then(hex_value)?;
                let low = input.next().and_then(hex_value)?;
                bytes.push(high << 4 | low);
            }
            b'?' | b'#' => return None,
            byte => bytes.push(byte),
        }
    }
    if bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

#[cfg(any(target_os = "linux", test))]
fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
pub(crate) mod portal {
    use super::path_from_file_uri;
    use futures_lite::StreamExt;
    use processlama_application::{
        CancelToken, FileChooserMode, FileChooserOutcome, FileChooserRequest,
    };
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
    use zbus::{Connection, MessageStream, Proxy, proxy::CacheProperties};

    pub(crate) const DESTINATION: &str = "org.freedesktop.portal.Desktop";
    pub(crate) const DESKTOP: &str = "/org/freedesktop/portal/desktop";
    const CHOOSER: &str = "org.freedesktop.portal.FileChooser";
    pub(crate) const REQUEST: &str = "org.freedesktop.portal.Request";
    const DBUS: &str = "org.freedesktop.DBus";
    /// Bounds the method call; the first call may start the portal service.
    const CALL_TIMEOUT: Duration = Duration::from_secs(25);
    const CLOSE_TIMEOUT: Duration = Duration::from_millis(500);
    const CANCEL_POLL: Duration = Duration::from_millis(100);
    const MAX_RESPONSE_BYTES: usize = 256 * 1024;

    type Dictionary = HashMap<String, OwnedValue>;
    type Done = Box<dyn FnOnce(FileChooserOutcome) + Send>;

    static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

    /// The session bus, or `None` when there is none.
    pub(crate) fn session() -> Option<Connection> {
        zbus::block_on(async {
            zbus::connection::Builder::session()
                .ok()?
                .method_timeout(CALL_TIMEOUT)
                .build()
                .await
                .ok()
        })
    }

    /// Runs one request on its own thread and calls `done` exactly once, also
    /// when the thread cannot start or the request panics.
    pub(crate) fn spawn(
        request: FileChooserRequest,
        cancel: CancelToken,
        done: Done,
        connect: impl FnOnce() -> Option<Connection> + Send + 'static,
    ) {
        let done = Arc::new(Mutex::new(Some(done)));
        let finish = {
            let done = Arc::clone(&done);
            move |outcome| {
                let callback = done.lock().ok().and_then(|mut slot| slot.take());
                if let Some(callback) = callback {
                    callback(outcome);
                }
            }
        };
        let worker_finish = finish.clone();
        let spawned = std::thread::Builder::new()
            .name("file-chooser".into())
            .spawn(move || {
                let outcome =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match connect() {
                        Some(connection) => zbus::block_on(choose(&connection, &request, &cancel)),
                        None => FileChooserOutcome::Unavailable,
                    }))
                    .unwrap_or(FileChooserOutcome::Failed);
                worker_finish(outcome);
            });
        if spawned.is_err() {
            finish(FileChooserOutcome::Failed);
        }
    }

    enum Ending {
        Response(Option<zbus::Result<zbus::Message>>),
        Cancelled,
        OwnerLost,
    }

    /// Asks the portal on `connection` and waits for its answer or `cancel`.
    pub(crate) async fn choose(
        connection: &Connection,
        request: &FileChooserRequest,
        cancel: &CancelToken,
    ) -> FileChooserOutcome {
        if cancel.is_canceled() {
            return FileChooserOutcome::Cancelled;
        }
        let token = format!(
            "processlama{}_{}",
            std::process::id(),
            NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
        );
        // A bus connection has a unique name; the portal derives the request
        // path from it. A peer-to-peer connection (tests) has none.
        let sender = connection
            .unique_name()
            .map(|name| name.as_str().trim_start_matches(':').replace('.', "_"));

        // Subscribe before calling: the answer can arrive before the reply.
        let Some(mut responses) = responses(connection, sender.as_deref()).await else {
            return FileChooserOutcome::Unavailable;
        };
        let mut owners = match sender {
            Some(_) => match owner_changes(connection).await {
                Some(stream) => Some(stream),
                None => return FileChooserOutcome::Unavailable,
            },
            None => None,
        };
        let Some(chooser) = proxy(connection, DESKTOP, CHOOSER).await else {
            return FileChooserOutcome::Unavailable;
        };
        let Some(options) = options(request, &token) else {
            return FileChooserOutcome::Failed;
        };
        let method = match request.mode {
            FileChooserMode::Open => "OpenFile",
            FileChooserMode::Save => "SaveFile",
        };
        let handle: OwnedObjectPath = match chooser
            .call(method, &("", request.title.as_str(), options))
            .await
        {
            Ok(handle) => handle,
            Err(error) => return call_failure(&error),
        };

        let response = async {
            loop {
                match responses.next().await {
                    Some(Ok(message))
                        if message.header().path().map(|path| path.as_str())
                            != Some(handle.as_str()) => {}
                    other => return Ending::Response(other),
                }
            }
        };
        let cancelled = async {
            loop {
                async_io::Timer::after(CANCEL_POLL).await;
                if cancel.is_canceled() {
                    return Ending::Cancelled;
                }
            }
        };
        let owner_lost = async {
            let Some(owners) = owners.as_mut() else {
                return std::future::pending().await;
            };
            loop {
                match owners.next().await {
                    Some(Ok(message)) if !lost_owner(&message) => {}
                    _ => return Ending::OwnerLost,
                }
            }
        };
        let ending =
            futures_lite::future::or(response, futures_lite::future::or(cancelled, owner_lost))
                .await;
        match ending {
            Ending::Response(Some(Ok(message))) => decode(&message),
            Ending::Response(_) | Ending::OwnerLost => FileChooserOutcome::Failed,
            Ending::Cancelled => {
                close(connection, &handle).await;
                FileChooserOutcome::Cancelled
            }
        }
    }

    async fn proxy<'a>(
        connection: &'a Connection,
        path: &'a str,
        interface: &'a str,
    ) -> Option<Proxy<'a>> {
        zbus::proxy::Builder::new(connection)
            .destination(DESTINATION)
            .ok()?
            .path(path)
            .ok()?
            .interface(interface)
            .ok()?
            .cache_properties(CacheProperties::No)
            .build()
            .await
            .ok()
    }

    async fn responses(connection: &Connection, sender: Option<&str>) -> Option<MessageStream> {
        let mut rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(REQUEST)
            .ok()?
            .member("Response")
            .ok()?;
        if let Some(sender) = sender {
            rule = rule
                .path_namespace(format!("{DESKTOP}/request/{sender}"))
                .ok()?;
        }
        MessageStream::for_match_rule(rule.build(), connection, Some(16))
            .await
            .ok()
    }

    async fn owner_changes(connection: &Connection) -> Option<MessageStream> {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(DBUS)
            .ok()?
            .interface(DBUS)
            .ok()?
            .member("NameOwnerChanged")
            .ok()?
            .arg(0, DESTINATION)
            .ok()?
            .build();
        MessageStream::for_match_rule(rule, connection, Some(8))
            .await
            .ok()
    }

    /// Whether a `NameOwnerChanged` for the portal says its owner went away.
    fn lost_owner(message: &zbus::Message) -> bool {
        match message.body().deserialize::<(String, String, String)>() {
            Ok((name, old, _new)) => name == DESTINATION && !old.is_empty(),
            Err(_) => true,
        }
    }

    async fn close(connection: &Connection, handle: &OwnedObjectPath) {
        let close = async {
            if let Some(request) = proxy(connection, handle.as_str(), REQUEST).await {
                let _: zbus::Result<()> = request.call("Close", &()).await;
            }
        };
        let deadline = async {
            async_io::Timer::after(CLOSE_TIMEOUT).await;
        };
        futures_lite::future::or(close, deadline).await;
    }

    /// No portal, or one without a file chooser: the window uses its own
    /// dialog. Any other refusal is a failure.
    fn call_failure(error: &zbus::Error) -> FileChooserOutcome {
        const UNREACHABLE: [&str; 9] = [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NameHasNoOwner",
            "org.freedesktop.DBus.Error.UnknownMethod",
            "org.freedesktop.DBus.Error.UnknownInterface",
            "org.freedesktop.DBus.Error.UnknownObject",
            "org.freedesktop.DBus.Error.NoReply",
            "org.freedesktop.DBus.Error.Timeout",
            "org.freedesktop.DBus.Error.TimedOut",
            "org.freedesktop.DBus.Error.Disconnected",
        ];
        match error {
            zbus::Error::MethodError(name, _, _) => {
                let name = name.as_str();
                if UNREACHABLE.contains(&name)
                    || name.starts_with("org.freedesktop.DBus.Error.Spawn")
                {
                    FileChooserOutcome::Unavailable
                } else {
                    FileChooserOutcome::Failed
                }
            }
            zbus::Error::FDO(error) => match error.as_ref() {
                zbus::fdo::Error::ServiceUnknown(_)
                | zbus::fdo::Error::NameHasNoOwner(_)
                | zbus::fdo::Error::UnknownMethod(_)
                | zbus::fdo::Error::UnknownInterface(_)
                | zbus::fdo::Error::UnknownObject(_)
                | zbus::fdo::Error::NoReply(_)
                | zbus::fdo::Error::Timeout(_)
                | zbus::fdo::Error::TimedOut(_)
                | zbus::fdo::Error::Disconnected(_) => FileChooserOutcome::Unavailable,
                _ => FileChooserOutcome::Failed,
            },
            zbus::Error::InputOutput(_) | zbus::Error::InterfaceNotFound => {
                FileChooserOutcome::Unavailable
            }
            _ => FileChooserOutcome::Failed,
        }
    }

    fn options(request: &FileChooserRequest, token: &str) -> Option<Dictionary> {
        let mut options = Dictionary::new();
        options.insert("handle_token".into(), owned(Value::from(token))?);
        options.insert("modal".into(), owned(Value::from(true))?);
        let filters: Vec<(String, Vec<(u32, String)>)> = request
            .filters
            .iter()
            .map(|filter| {
                (
                    filter.name.clone(),
                    filter
                        .patterns
                        .iter()
                        .map(|pattern| (0_u32, pattern.clone()))
                        .collect(),
                )
            })
            .collect();
        if let Some(first) = filters.first().cloned() {
            options.insert("current_filter".into(), owned(Value::from(first))?);
            options.insert("filters".into(), owned(Value::from(filters))?);
        }
        if request.mode == FileChooserMode::Open {
            options.insert("multiple".into(), owned(Value::from(false))?);
        }
        if let (FileChooserMode::Save, Some(name)) = (request.mode, &request.current_name) {
            options.insert("current_name".into(), owned(Value::from(name.as_str()))?);
        }
        if let Some(folder) = request.current_folder.as_deref().and_then(existing_folder) {
            options.insert("current_folder".into(), owned(Value::from(folder))?);
        }
        Some(options)
    }

    fn owned(value: Value<'_>) -> Option<OwnedValue> {
        value.try_into().ok()
    }

    /// The nearest existing folder of `preferred`, NUL-terminated as the
    /// portal expects. Choosers refuse a starting folder that does not exist.
    fn existing_folder(preferred: &str) -> Option<Vec<u8>> {
        use std::os::unix::ffi::OsStrExt;
        let existing = std::path::Path::new(preferred)
            .ancestors()
            .find(|path| path.is_absolute() && path.is_dir())?;
        let mut folder = existing.as_os_str().as_bytes().to_vec();
        folder.push(0);
        Some(folder)
    }

    /// Response codes: 0 chosen, 1 cancelled by the user, 2 ended otherwise.
    fn decode(message: &zbus::Message) -> FileChooserOutcome {
        if message.body().data().len() > MAX_RESPONSE_BYTES {
            return FileChooserOutcome::Failed;
        }
        let Ok((code, mut results)) = message.body().deserialize::<(u32, Dictionary)>() else {
            return FileChooserOutcome::Failed;
        };
        match code {
            0 => results
                .remove("uris")
                .and_then(|uris| Vec::<String>::try_from(uris).ok())
                .and_then(|uris| uris.into_iter().next())
                .and_then(|uri| path_from_file_uri(&uri))
                .map_or(FileChooserOutcome::Failed, FileChooserOutcome::Selected),
            1 => FileChooserOutcome::Cancelled,
            _ => FileChooserOutcome::Failed,
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "file_chooser_portal_tests.rs"]
mod portal_tests;

#[cfg(test)]
mod tests {
    use super::path_from_file_uri;

    #[test]
    fn file_uris_decode_to_local_paths() {
        assert_eq!(
            path_from_file_uri("file:///home/me/Documents/Report%20Q3%20%C3%BC.json").as_deref(),
            Some("/home/me/Documents/Report Q3 ü.json")
        );
        assert_eq!(
            path_from_file_uri("file://localhost/tmp/a.txt").as_deref(),
            Some("/tmp/a.txt")
        );
    }

    #[test]
    fn non_local_or_malformed_uris_are_rejected() {
        for uri in [
            "https://example.invalid/a.txt",
            "file://host/tmp/a.txt",
            "file://relative.txt",
            "/tmp/a.txt",
            "file:///tmp/a%2",
            "file:///tmp/a%zz",
            "file:///tmp/a%00b",
            "file:///tmp/a?b",
            "file:///tmp/a#b",
            "file:///tmp/%FF",
        ] {
            assert_eq!(path_from_file_uri(uri), None, "{uri}");
        }
    }
}
