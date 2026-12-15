//! File pickers: the desktop's own chooser for opening and saving files.
//!
//! [`FilePicker`] owns every request's lifecycle. One request per
//! [`FilePurpose`] runs at a time; a second request for the same purpose while
//! one is open is rejected. Each started request ends in exactly one
//! [`FileChoice`]: selected, cancelled, unavailable (the window falls back to
//! its own dialog) or failed. Results that arrive after the request was
//! replaced or the picker was disposed are dropped.

use crate::events::CoreEvent;
use crate::ports::EventSink;
use crate::remote_ports::CancelToken;
use std::sync::Arc;

/// What a picker is for. It fixes the mode, filters and default suffix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FilePurpose {
    OpenSnapshot,
    ExportSnapshot,
    SaveDiagnostics,
}

impl FilePurpose {
    pub const ALL: [Self; 3] = [
        Self::OpenSnapshot,
        Self::ExportSnapshot,
        Self::SaveDiagnostics,
    ];

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|purpose| purpose.name() == value)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::OpenSnapshot => "openSnapshot",
            Self::ExportSnapshot => "exportSnapshot",
            Self::SaveDiagnostics => "saveDiagnostics",
        }
    }

    fn mode(self) -> FileChooserMode {
        match self {
            Self::OpenSnapshot => FileChooserMode::Open,
            Self::ExportSnapshot | Self::SaveDiagnostics => FileChooserMode::Save,
        }
    }

    fn filter(self) -> FileFilter {
        match self {
            Self::OpenSnapshot | Self::ExportSnapshot => FileFilter {
                name: "JSON".into(),
                patterns: vec!["*.json".into()],
            },
            Self::SaveDiagnostics => FileFilter {
                name: "Text".into(),
                patterns: vec!["*.txt".into()],
            },
        }
    }

    /// Appended to a saved file name without an extension, as Qt's
    /// `FileDialog.defaultSuffix` does.
    fn default_suffix(self) -> Option<&'static str> {
        match self {
            Self::OpenSnapshot => None,
            Self::ExportSnapshot => Some("json"),
            Self::SaveDiagnostics => Some("txt"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileChooserMode {
    /// One existing file.
    Open,
    /// A destination for a new file.
    Save,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFilter {
    pub name: String,
    /// Glob patterns such as `*.json`.
    pub patterns: Vec<String>,
}

/// One chooser request as the platform adapter receives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChooserRequest {
    pub mode: FileChooserMode,
    /// The localized window title.
    pub title: String,
    pub filters: Vec<FileFilter>,
    /// The suggested file name of a save request.
    pub current_name: Option<String>,
    /// The folder the chooser starts in (a local path).
    pub current_folder: Option<String>,
}

/// How a chooser request ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileChooserOutcome {
    /// A local path.
    Selected(String),
    /// The user dismissed the chooser.
    Cancelled,
    /// No desktop chooser is reachable; the window shows its own dialog.
    Unavailable,
    /// The chooser failed.
    Failed,
}

/// The desktop's file chooser.
pub trait FileChooser: Send + Sync {
    /// Whether this platform routes pickers through the adapter at all.
    fn is_supported(&self) -> bool;
    /// Starts one request without blocking. `done` runs exactly once, on any
    /// thread. After `cancel` the adapter closes the chooser and reports
    /// [`FileChooserOutcome::Cancelled`].
    fn start(
        &self,
        request: FileChooserRequest,
        cancel: CancelToken,
        done: Box<dyn FnOnce(FileChooserOutcome) + Send>,
    );
}

/// The window's request for a picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePick {
    pub purpose: FilePurpose,
    pub title: String,
    pub suggested_name: Option<String>,
    pub current_folder: Option<String>,
}

/// The terminal result of one pick, for the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChoice {
    pub purpose: FilePurpose,
    pub outcome: FileChooserOutcome,
}

struct ActivePick {
    purpose: FilePurpose,
    request: u64,
    cancel: CancelToken,
}

pub struct FilePicker {
    chooser: Arc<dyn FileChooser>,
    sink: Arc<dyn EventSink>,
    next_request: u64,
    active: Vec<ActivePick>,
    disposed: bool,
}

impl FilePicker {
    pub fn new(chooser: Arc<dyn FileChooser>, sink: Arc<dyn EventSink>) -> Self {
        Self {
            chooser,
            sink,
            next_request: 1,
            active: Vec::new(),
            disposed: false,
        }
    }

    pub fn is_supported(&self) -> bool {
        self.chooser.is_supported()
    }

    pub fn is_active(&self, purpose: FilePurpose) -> bool {
        self.active.iter().any(|pick| pick.purpose == purpose)
    }

    /// Starts a pick. Returns an immediate result when the platform has no
    /// chooser (the window falls back to its own dialog); `None` when the
    /// request started or was rejected as a duplicate.
    pub fn start(&mut self, pick: FilePick) -> Option<FileChoice> {
        if self.disposed {
            return None;
        }
        if !self.chooser.is_supported() {
            return Some(FileChoice {
                purpose: pick.purpose,
                outcome: FileChooserOutcome::Unavailable,
            });
        }
        if self.is_active(pick.purpose) {
            return None;
        }
        let request = self.next_request;
        self.next_request += 1;
        let cancel = CancelToken::default();
        self.active.push(ActivePick {
            purpose: pick.purpose,
            request,
            cancel: cancel.clone(),
        });
        let purpose = pick.purpose;
        let chooser_request = FileChooserRequest {
            mode: purpose.mode(),
            title: pick.title,
            filters: vec![purpose.filter()],
            current_name: match purpose.mode() {
                FileChooserMode::Save => pick.suggested_name.filter(|name| !name.is_empty()),
                FileChooserMode::Open => None,
            },
            current_folder: pick.current_folder.filter(|folder| !folder.is_empty()),
        };
        let sink = Arc::clone(&self.sink);
        self.chooser.start(
            chooser_request,
            cancel,
            Box::new(move |outcome| sink.post(CoreEvent::FileChosen { request, outcome })),
        );
        None
    }

    /// Ends the request `request`. Stale results return `None`.
    pub fn finish(&mut self, request: u64, outcome: FileChooserOutcome) -> Option<FileChoice> {
        if self.disposed {
            return None;
        }
        let index = self
            .active
            .iter()
            .position(|pick| pick.request == request)?;
        let pick = self.active.remove(index);
        let outcome = match outcome {
            FileChooserOutcome::Selected(path) => {
                FileChooserOutcome::Selected(with_default_suffix(path, pick.purpose))
            }
            other => other,
        };
        Some(FileChoice {
            purpose: pick.purpose,
            outcome,
        })
    }

    /// Closes every open chooser; later results are dropped.
    pub fn dispose(&mut self) {
        for pick in self.active.drain(..) {
            pick.cancel.cancel();
        }
        self.disposed = true;
    }
}

fn with_default_suffix(path: String, purpose: FilePurpose) -> String {
    let Some(suffix) = purpose.default_suffix() else {
        return path;
    };
    let name = path.rsplit(['/', '\\']).next().unwrap_or(&path);
    if name.is_empty() || name.contains('.') {
        path
    } else {
        format!("{path}.{suffix}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    type Done = Box<dyn FnOnce(FileChooserOutcome) + Send>;

    #[derive(Default)]
    struct FakeChooser {
        unsupported: bool,
        started: Mutex<Vec<(FileChooserRequest, CancelToken, Option<Done>)>>,
    }

    impl FakeChooser {
        fn complete(&self, index: usize, outcome: FileChooserOutcome) {
            let done = self.started.lock().unwrap()[index].2.take().unwrap();
            done(outcome);
        }
        fn request(&self, index: usize) -> FileChooserRequest {
            self.started.lock().unwrap()[index].0.clone()
        }
        fn cancelled(&self, index: usize) -> bool {
            self.started.lock().unwrap()[index].1.is_canceled()
        }
        fn count(&self) -> usize {
            self.started.lock().unwrap().len()
        }
    }

    impl FileChooser for FakeChooser {
        fn is_supported(&self) -> bool {
            !self.unsupported
        }
        fn start(&self, request: FileChooserRequest, cancel: CancelToken, done: Done) {
            self.started
                .lock()
                .unwrap()
                .push((request, cancel, Some(done)));
        }
    }

    #[derive(Default)]
    struct Sink(Mutex<Vec<CoreEvent>>);

    impl EventSink for Sink {
        fn post(&self, event: CoreEvent) {
            self.0.lock().unwrap().push(event);
        }
    }

    impl Sink {
        fn take(&self) -> Vec<(u64, FileChooserOutcome)> {
            self.0
                .lock()
                .unwrap()
                .drain(..)
                .map(|event| match event {
                    CoreEvent::FileChosen { request, outcome } => (request, outcome),
                    other => panic!("unexpected {other:?}"),
                })
                .collect()
        }
    }

    fn picker(chooser: FakeChooser) -> (FilePicker, Arc<FakeChooser>, Arc<Sink>) {
        let chooser = Arc::new(chooser);
        let sink = Arc::new(Sink::default());
        (
            FilePicker::new(chooser.clone(), sink.clone()),
            chooser,
            sink,
        )
    }

    fn pick(purpose: FilePurpose) -> FilePick {
        FilePick {
            purpose,
            title: "Title".into(),
            suggested_name: Some("name.processlama-snapshot.json".into()),
            current_folder: Some("/home/me/Documents".into()),
        }
    }

    /// Feeds every posted result back, as the core does on the GUI thread.
    fn deliver(picker: &mut FilePicker, sink: &Sink) -> Vec<FileChoice> {
        sink.take()
            .into_iter()
            .filter_map(|(request, outcome)| picker.finish(request, outcome))
            .collect()
    }

    #[test]
    fn purposes_round_trip_their_names() {
        for purpose in FilePurpose::ALL {
            assert_eq!(FilePurpose::parse(purpose.name()), Some(purpose));
        }
        assert_eq!(FilePurpose::parse("other"), None);
    }

    #[test]
    fn open_requests_carry_filters_and_folder_but_no_name() {
        let (mut picker, chooser, sink) = picker(FakeChooser::default());
        assert_eq!(picker.start(pick(FilePurpose::OpenSnapshot)), None);
        assert_eq!(
            chooser.request(0),
            FileChooserRequest {
                mode: FileChooserMode::Open,
                title: "Title".into(),
                filters: vec![FileFilter {
                    name: "JSON".into(),
                    patterns: vec!["*.json".into()],
                }],
                current_name: None,
                current_folder: Some("/home/me/Documents".into()),
            }
        );
        chooser.complete(0, FileChooserOutcome::Selected("/tmp/a.json".into()));
        assert_eq!(
            deliver(&mut picker, &sink),
            vec![FileChoice {
                purpose: FilePurpose::OpenSnapshot,
                outcome: FileChooserOutcome::Selected("/tmp/a.json".into()),
            }]
        );
        assert!(!picker.is_active(FilePurpose::OpenSnapshot));
    }

    #[test]
    fn save_requests_suggest_a_name_and_append_the_default_suffix() {
        let (mut picker, chooser, sink) = picker(FakeChooser::default());
        picker.start(pick(FilePurpose::ExportSnapshot));
        picker.start(FilePick {
            suggested_name: Some("processlama-diagnostics.txt".into()),
            ..pick(FilePurpose::SaveDiagnostics)
        });
        assert_eq!(chooser.request(0).mode, FileChooserMode::Save);
        assert_eq!(
            chooser.request(0).current_name.as_deref(),
            Some("name.processlama-snapshot.json")
        );
        assert_eq!(chooser.request(1).filters[0].patterns, vec!["*.txt"]);
        chooser.complete(0, FileChooserOutcome::Selected("/tmp/export".into()));
        chooser.complete(1, FileChooserOutcome::Selected("/tmp/diag.log".into()));
        assert_eq!(
            deliver(&mut picker, &sink),
            vec![
                FileChoice {
                    purpose: FilePurpose::ExportSnapshot,
                    outcome: FileChooserOutcome::Selected("/tmp/export.json".into()),
                },
                FileChoice {
                    purpose: FilePurpose::SaveDiagnostics,
                    outcome: FileChooserOutcome::Selected("/tmp/diag.log".into()),
                },
            ]
        );
    }

    #[test]
    fn a_second_request_for_an_open_purpose_is_rejected() {
        let (mut picker, chooser, sink) = picker(FakeChooser::default());
        picker.start(pick(FilePurpose::OpenSnapshot));
        assert_eq!(picker.start(pick(FilePurpose::OpenSnapshot)), None);
        assert_eq!(chooser.count(), 1);
        chooser.complete(0, FileChooserOutcome::Cancelled);
        assert_eq!(
            deliver(&mut picker, &sink),
            vec![FileChoice {
                purpose: FilePurpose::OpenSnapshot,
                outcome: FileChooserOutcome::Cancelled,
            }]
        );
        // The purpose is free again: cancel, then reopen.
        picker.start(pick(FilePurpose::OpenSnapshot));
        assert_eq!(chooser.count(), 2);
    }

    #[test]
    fn unsupported_platforms_fall_back_immediately() {
        let (mut picker, chooser, _sink) = picker(FakeChooser {
            unsupported: true,
            ..FakeChooser::default()
        });
        assert_eq!(
            picker.start(pick(FilePurpose::SaveDiagnostics)),
            Some(FileChoice {
                purpose: FilePurpose::SaveDiagnostics,
                outcome: FileChooserOutcome::Unavailable,
            })
        );
        assert_eq!(chooser.count(), 0);
    }

    #[test]
    fn unavailable_and_failed_outcomes_reach_the_window() {
        let (mut picker, chooser, sink) = picker(FakeChooser::default());
        picker.start(pick(FilePurpose::OpenSnapshot));
        picker.start(pick(FilePurpose::ExportSnapshot));
        chooser.complete(0, FileChooserOutcome::Unavailable);
        chooser.complete(1, FileChooserOutcome::Failed);
        let outcomes: Vec<_> = deliver(&mut picker, &sink)
            .into_iter()
            .map(|choice| choice.outcome)
            .collect();
        assert_eq!(
            outcomes,
            vec![FileChooserOutcome::Unavailable, FileChooserOutcome::Failed]
        );
    }

    #[test]
    fn unknown_and_repeated_results_are_dropped() {
        let (mut picker, chooser, sink) = picker(FakeChooser::default());
        picker.start(pick(FilePurpose::OpenSnapshot));
        assert_eq!(picker.finish(99, FileChooserOutcome::Cancelled), None);
        chooser.complete(0, FileChooserOutcome::Cancelled);
        let posted = sink.take();
        let (request, outcome) = posted[0].clone();
        assert!(picker.finish(request, outcome.clone()).is_some());
        assert_eq!(picker.finish(request, outcome), None);
    }

    #[test]
    fn dispose_cancels_open_choosers_and_drops_late_results() {
        let (mut picker, chooser, sink) = picker(FakeChooser::default());
        picker.start(pick(FilePurpose::OpenSnapshot));
        picker.dispose();
        assert!(chooser.cancelled(0));
        chooser.complete(0, FileChooserOutcome::Selected("/tmp/late.json".into()));
        assert_eq!(deliver(&mut picker, &sink), Vec::new());
        assert_eq!(picker.start(pick(FilePurpose::OpenSnapshot)), None);
        assert_eq!(chooser.count(), 1);
    }

    #[test]
    fn default_suffix_respects_existing_extensions_and_folders() {
        assert_eq!(
            with_default_suffix("/a.b/report".into(), FilePurpose::ExportSnapshot),
            "/a.b/report.json"
        );
        assert_eq!(
            with_default_suffix("C:\\x\\report".into(), FilePurpose::SaveDiagnostics),
            "C:\\x\\report.txt"
        );
        assert_eq!(
            with_default_suffix("/tmp/a.json".into(), FilePurpose::ExportSnapshot),
            "/tmp/a.json"
        );
        assert_eq!(
            with_default_suffix("/tmp/a".into(), FilePurpose::OpenSnapshot),
            "/tmp/a"
        );
    }
}
