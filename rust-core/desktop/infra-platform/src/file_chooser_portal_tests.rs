//! The portal client against a fake `org.freedesktop.portal.FileChooser` on a
//! private peer-to-peer D-Bus connection: no session bus or desktop needed.

use super::portal::{DESKTOP, REQUEST, choose, spawn};
use processlama_application::{
    CancelToken, FileChooserMode, FileChooserOutcome, FileChooserRequest, FileFilter,
};
use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{Connection, Guid};

type Dictionary = HashMap<String, OwnedValue>;

/// What the fake portal answers.
#[derive(Clone)]
enum Answer {
    /// A `Response` signal with this code and these URIs.
    Respond(u32, Vec<String>),
    /// No answer until the request is closed.
    Wait,
    /// A D-Bus error from the method call.
    Refuse(&'static str),
}

#[derive(Debug, Default)]
struct Log {
    calls: Vec<(String, String, Dictionary)>,
    closed: Vec<String>,
}

struct FakeChooser {
    answer: Answer,
    log: Arc<Mutex<Log>>,
}

struct FakeRequest {
    path: String,
    log: Arc<Mutex<Log>>,
}

#[zbus::interface(name = "org.freedesktop.portal.Request")]
impl FakeRequest {
    fn close(&self) {
        self.log.lock().unwrap().closed.push(self.path.clone());
    }
}

impl FakeChooser {
    async fn answer(
        &self,
        method: &str,
        title: &str,
        options: Dictionary,
        connection: &Connection,
    ) -> Result<OwnedObjectPath, zbus::fdo::Error> {
        let token: String = options
            .get("handle_token")
            .cloned()
            .and_then(|value| value.try_into().ok())
            .unwrap_or_default();
        self.log
            .lock()
            .unwrap()
            .calls
            .push((method.into(), title.into(), options));
        let path = format!("{DESKTOP}/request/test/{token}");
        match self.answer.clone() {
            Answer::Refuse(name) => {
                return Err(match name {
                    "unknown-method" => zbus::fdo::Error::UnknownMethod("no".into()),
                    _ => zbus::fdo::Error::AccessDenied("no".into()),
                });
            }
            Answer::Wait => {
                connection
                    .object_server()
                    .at(
                        path.as_str(),
                        FakeRequest {
                            path: path.clone(),
                            log: Arc::clone(&self.log),
                        },
                    )
                    .await
                    .unwrap();
            }
            Answer::Respond(code, uris) => {
                let mut results = Dictionary::new();
                if !uris.is_empty() {
                    results.insert(
                        "uris".into(),
                        OwnedValue::try_from(zbus::zvariant::Value::from(uris)).unwrap(),
                    );
                }
                // Emitted before the method returns: the client must have
                // subscribed before calling.
                SignalEmitter::new(connection, path.as_str())
                    .unwrap()
                    .emit(REQUEST, "Response", &(code, results))
                    .await
                    .unwrap();
            }
        }
        Ok(OwnedObjectPath::try_from(path).unwrap())
    }
}

#[zbus::interface(name = "org.freedesktop.portal.FileChooser")]
impl FakeChooser {
    async fn open_file(
        &self,
        _parent: &str,
        title: &str,
        options: Dictionary,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<OwnedObjectPath, zbus::fdo::Error> {
        self.answer("OpenFile", title, options, connection).await
    }

    async fn save_file(
        &self,
        _parent: &str,
        title: &str,
        options: Dictionary,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<OwnedObjectPath, zbus::fdo::Error> {
        self.answer("SaveFile", title, options, connection).await
    }
}

/// A client connection to a fake portal (or to an empty peer when `answer`
/// is `None`), the server kept alive alongside it.
fn connect(answer: Option<Answer>) -> (Connection, Connection, Arc<Mutex<Log>>) {
    let log = Arc::new(Mutex::new(Log::default()));
    let (server, client) = UnixStream::pair().unwrap();
    let server = zbus::connection::Builder::async_io_unix_stream(server)
        .server(Guid::generate())
        .unwrap()
        .p2p();
    let server = match answer {
        Some(answer) => server
            .serve_at(
                DESKTOP,
                FakeChooser {
                    answer,
                    log: Arc::clone(&log),
                },
            )
            .unwrap(),
        None => server,
    };
    let client = zbus::connection::Builder::async_io_unix_stream(client)
        .p2p()
        .method_timeout(Duration::from_secs(2));
    let (server, client) =
        zbus::block_on(futures_lite::future::zip(server.build(), client.build()));
    (client.unwrap(), server.unwrap(), log)
}

fn open_request() -> FileChooserRequest {
    FileChooserRequest {
        mode: FileChooserMode::Open,
        title: "Open snapshot".into(),
        filters: vec![FileFilter {
            name: "JSON".into(),
            patterns: vec!["*.json".into()],
        }],
        current_name: None,
        current_folder: Some(
            std::env::temp_dir()
                .join("missing/below")
                .display()
                .to_string(),
        ),
    }
}

fn save_request() -> FileChooserRequest {
    FileChooserRequest {
        mode: FileChooserMode::Save,
        current_name: Some("export.processlama-snapshot.json".into()),
        ..open_request()
    }
}

fn run(answer: Answer, request: &FileChooserRequest) -> (FileChooserOutcome, Arc<Mutex<Log>>) {
    let (client, _server, log) = connect(Some(answer));
    let outcome = zbus::block_on(choose(&client, request, &CancelToken::default()));
    (outcome, log)
}

fn string(options: &Dictionary, key: &str) -> Option<String> {
    options
        .get(key)
        .cloned()
        .and_then(|value| value.try_into().ok())
}

#[test]
fn open_file_selects_a_local_path_with_filters_and_folder() {
    let (outcome, log) = run(
        Answer::Respond(0, vec!["file:///tmp/a%20b.json".into()]),
        &open_request(),
    );
    assert_eq!(
        outcome,
        FileChooserOutcome::Selected("/tmp/a b.json".into())
    );
    let log = log.lock().unwrap();
    let (method, title, options) = &log.calls[0];
    assert_eq!(
        (method.as_str(), title.as_str()),
        ("OpenFile", "Open snapshot")
    );
    let filters: Vec<(String, Vec<(u32, String)>)> = options["filters"].clone().try_into().unwrap();
    assert_eq!(filters, vec![("JSON".into(), vec![(0, "*.json".into())])]);
    let multiple: bool = options["multiple"].clone().try_into().unwrap();
    assert!(!multiple);
    assert_eq!(string(options, "current_name"), None);
    // The nearest existing folder, NUL-terminated.
    let folder: Vec<u8> = options["current_folder"].clone().try_into().unwrap();
    let mut expected = std::env::temp_dir().display().to_string().into_bytes();
    expected.push(0);
    assert_eq!(folder, expected);
}

#[test]
fn save_file_suggests_the_name() {
    let (outcome, log) = run(
        Answer::Respond(0, vec!["file:///tmp/export.json".into()]),
        &save_request(),
    );
    assert_eq!(
        outcome,
        FileChooserOutcome::Selected("/tmp/export.json".into())
    );
    let log = log.lock().unwrap();
    let (method, _, options) = &log.calls[0];
    assert_eq!(method, "SaveFile");
    assert_eq!(
        string(options, "current_name").as_deref(),
        Some("export.processlama-snapshot.json")
    );
    assert!(!options.contains_key("multiple"));
}

#[test]
fn user_cancel_and_other_endings_are_typed() {
    assert_eq!(
        run(Answer::Respond(1, Vec::new()), &open_request()).0,
        FileChooserOutcome::Cancelled
    );
    assert_eq!(
        run(Answer::Respond(2, Vec::new()), &open_request()).0,
        FileChooserOutcome::Failed
    );
}

#[test]
fn malformed_selections_fail() {
    for uris in [
        Vec::new(),
        vec!["https://example.invalid/a.json".to_owned()],
        vec!["file:///tmp/a%00.json".to_owned()],
    ] {
        assert_eq!(
            run(Answer::Respond(0, uris), &open_request()).0,
            FileChooserOutcome::Failed
        );
    }
}

#[test]
fn a_missing_chooser_is_unavailable_and_a_refusal_fails() {
    let (client, _server, _log) = connect(None);
    assert_eq!(
        zbus::block_on(choose(&client, &open_request(), &CancelToken::default())),
        FileChooserOutcome::Unavailable
    );
    assert_eq!(
        run(Answer::Refuse("unknown-method"), &open_request()).0,
        FileChooserOutcome::Unavailable
    );
    assert_eq!(
        run(Answer::Refuse("denied"), &open_request()).0,
        FileChooserOutcome::Failed
    );
}

#[test]
fn cancelling_closes_the_open_request() {
    let (client, _server, log) = connect(Some(Answer::Wait));
    let cancel = CancelToken::default();
    let canceller = {
        let cancel = cancel.clone();
        let log = Arc::clone(&log);
        std::thread::spawn(move || {
            // Cancel once the chooser is open.
            while log.lock().unwrap().calls.is_empty() {
                std::thread::sleep(Duration::from_millis(10));
            }
            cancel.cancel();
        })
    };
    let outcome = zbus::block_on(choose(&client, &open_request(), &cancel));
    canceller.join().unwrap();
    assert_eq!(outcome, FileChooserOutcome::Cancelled);
    let log = log.lock().unwrap();
    assert_eq!(log.closed.len(), 1);
    assert!(log.closed[0].starts_with(&format!("{DESKTOP}/request/test/processlama")));
}

#[test]
fn an_already_cancelled_request_never_calls_the_portal() {
    let (client, _server, log) = connect(Some(Answer::Wait));
    let cancel = CancelToken::default();
    cancel.cancel();
    assert_eq!(
        zbus::block_on(choose(&client, &open_request(), &cancel)),
        FileChooserOutcome::Cancelled
    );
    assert!(log.lock().unwrap().calls.is_empty());
}

#[test]
fn spawned_requests_report_exactly_once() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (client, server, _log) =
        connect(Some(Answer::Respond(0, vec!["file:///tmp/x.json".into()])));
    let done = {
        let sender = sender.clone();
        Box::new(move |outcome| sender.send(outcome).unwrap())
    };
    spawn(open_request(), CancelToken::default(), done, move || {
        Some(client)
    });
    assert_eq!(
        receiver.recv_timeout(Duration::from_secs(10)).unwrap(),
        FileChooserOutcome::Selected("/tmp/x.json".into())
    );
    // No session bus: unavailable, also exactly once.
    let done = Box::new(move |outcome| sender.send(outcome).unwrap());
    spawn(open_request(), CancelToken::default(), done, || None);
    assert_eq!(
        receiver.recv_timeout(Duration::from_secs(10)).unwrap(),
        FileChooserOutcome::Unavailable
    );
    assert!(receiver.recv_timeout(Duration::from_millis(200)).is_err());
    drop(server);
}

#[test]
fn a_panicking_request_still_reports_once() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let done = Box::new(move |outcome| sender.send(outcome).unwrap());
    spawn(open_request(), CancelToken::default(), done, || {
        panic!("connect failed")
    });
    assert_eq!(
        receiver.recv_timeout(Duration::from_secs(10)).unwrap(),
        FileChooserOutcome::Failed
    );
    assert!(receiver.recv_timeout(Duration::from_millis(200)).is_err());
}
