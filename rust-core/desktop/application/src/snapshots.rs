//! Snapshot commands and document assembly. Workers handle file access and codecs.
use crate::{AppCore, CoreEvent, ToastTone};
use base64::{Engine, engine::general_purpose::STANDARD};
use processlama_domain::{
    CURRENT_SCHEMA_VERSION, ProcessIconRef, ProcessSnapshot, SnapshotDocument, SnapshotEntry,
    SnapshotHost,
};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

/// Icon bytes one snapshot embeds; the bound of one `icons.fetch`.
const SNAPSHOT_ICON_BYTES: usize = 4 * 1024 * 1024;

fn snapshot_icons(
    snapshot: &ProcessSnapshot,
    mut read: impl FnMut(&str) -> Option<Vec<u8>>,
) -> BTreeMap<String, String> {
    let mut icons = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut remaining = SNAPSHOT_ICON_BYTES;
    for record in &snapshot.processes {
        if let Some(ProcessIconRef::Remote(hash)) = &record.icon
            && seen.insert(hash)
            && let Some(bytes) = read(hash)
            && bytes.len() <= remaining
        {
            remaining -= bytes.len();
            icons.insert(hash.clone(), STANDARD.encode(bytes));
        }
    }
    icons
}

impl AppCore {
    fn snapshot_entry(&self, path: &str) -> Option<SnapshotEntry> {
        self.snapshots
            .iter()
            .find(|entry| entry.path == path)
            .cloned()
    }

    fn snapshot_host(&self, profile_id: &str) -> SnapshotHost {
        let profile = self.remote_state.profile(profile_id);
        let facts = self
            .remote
            .connection_state(profile_id)
            .hello
            .map(|hello| hello.facts)
            .or_else(|| profile.and_then(|profile| profile.last_known.clone()));
        SnapshotHost {
            display_name: profile.map(|p| p.display_name.clone()).unwrap_or_default(),
            alias: profile.map(|p| p.ssh_alias.clone()).unwrap_or_default(),
            operating_system: facts
                .as_ref()
                .map(|f| f.target.os().to_owned())
                .unwrap_or_default(),
            architecture: facts
                .as_ref()
                .map(|f| f.target.arch().to_owned())
                .unwrap_or_default(),
        }
    }

    fn import_snapshot_icons(&self, icons: BTreeMap<String, String>) {
        if icons.is_empty() {
            return;
        }
        let cache = Arc::clone(&self.ports.icon_cache);
        let sink = self.sink();
        self.spawn(move || {
            let mut changed = false;
            for (hash, encoded) in icons {
                if cache.path_for(&hash).is_none()
                    && let Ok(bytes) = STANDARD.decode(encoded)
                    && cache.store(&hash, &bytes).is_some()
                {
                    changed = true;
                }
            }
            if changed {
                sink.post(CoreEvent::SnapshotIconsImported);
            }
        });
    }

    pub(crate) fn refresh_snapshot_list(&self) {
        let store = Arc::clone(&self.ports.snapshots);
        let sink = self.sink();
        self.spawn(move || sink.post(CoreEvent::SnapshotsListed(store.list().unwrap_or_default())));
    }

    pub(crate) fn take_snapshot(&mut self) {
        let tab = &self.tabs[self.active];
        let snapshot = Arc::clone(tab.session.snapshot());
        let host = tab.profile_id.as_deref().map(|id| self.snapshot_host(id));
        let cache = Arc::clone(&self.ports.icon_cache);
        let store = Arc::clone(&self.ports.snapshots);
        let sink = self.sink();
        let wall = self.wall();
        self.spawn(move || {
            let icons = if host.is_some() {
                snapshot_icons(&snapshot, |hash| cache.read(hash))
            } else {
                BTreeMap::new()
            };
            let document = SnapshotDocument {
                schema_version: if host.is_some() {
                    CURRENT_SCHEMA_VERSION
                } else {
                    1
                },
                exported_at_unix_ms: wall,
                source: "ProcessLama".into(),
                display_name: None,
                host,
                icons,
                snapshot: (*snapshot).clone(),
            };
            sink.post(CoreEvent::SnapshotSaved(store.save(&document).map(|_| ())));
        });
    }

    pub(crate) fn open_snapshot(&mut self, path: String) {
        let tab = self.tabs[self.active].key.clone();
        let saved = self.snapshots.iter().any(|entry| entry.path == path);
        let store = Arc::clone(&self.ports.snapshots);
        let sink = self.sink();
        self.spawn(move || {
            let result = (|| {
                let stored = if saved {
                    path.clone()
                } else {
                    store.import(&path)?
                };
                let document = store.read(&stored)?;
                Ok((stored, document))
            })();
            sink.post(CoreEvent::SnapshotOpened { tab, path, result });
        });
    }

    pub(crate) fn on_snapshot_opened(
        &mut self,
        tab: &str,
        result: Result<(String, SnapshotDocument), String>,
    ) {
        match result {
            Ok((stored, document)) => {
                self.import_snapshot_icons(document.icons);
                let now = self.now();
                if let Some(tab) = self.tabs.iter_mut().find(|candidate| candidate.key == tab) {
                    tab.session
                        .load_snapshot(stored, Arc::new(document.snapshot), now);
                }
                self.toast("snapshotLoaded", vec![], ToastTone::Neutral);
                self.refresh_snapshot_list();
            }
            Err(error) => self.toast("snapshotLoadFailed", vec![error], ToastTone::Error),
        }
    }

    pub(crate) fn export_snapshot(&mut self, path: String, target: String) {
        let Some(entry) = self.snapshot_entry(&path) else {
            return;
        };
        let store = Arc::clone(&self.ports.snapshots);
        let sink = self.sink();
        self.spawn(move || {
            let result = store.export(&entry, &target);
            sink.post(CoreEvent::SnapshotExported { target, result });
        });
    }

    pub(crate) fn rename_snapshot(&mut self, path: String, name: String) {
        let Some(entry) = self.snapshot_entry(&path) else {
            return;
        };
        let name = name.trim().to_owned();
        if name.is_empty() {
            return;
        }
        let store = Arc::clone(&self.ports.snapshots);
        let sink = self.sink();
        self.spawn(move || sink.post(CoreEvent::SnapshotRenamed(store.rename(&entry, &name))));
    }

    pub(crate) fn delete_snapshot(&mut self, path: String) {
        let Some(entry) = self.snapshot_entry(&path) else {
            return;
        };
        let store = Arc::clone(&self.ports.snapshots);
        let sink = self.sink();
        self.spawn(move || {
            let result = store.delete(&entry);
            sink.post(CoreEvent::SnapshotDeleted { path, result });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use processlama_domain::ProcessRecord;

    #[test]
    fn snapshot_reads_each_hash_once_and_skips_icons_over_the_remaining_budget() {
        let snapshot = ProcessSnapshot {
            processes: ["a", "a", "large", "missing", "b"]
                .into_iter()
                .map(|hash| {
                    Arc::new(ProcessRecord {
                        icon: Some(ProcessIconRef::Remote(hash.into())),
                        ..Default::default()
                    })
                })
                .collect(),
            ..Default::default()
        };
        let mut reads = Vec::new();
        let icons = snapshot_icons(&snapshot, |hash| {
            reads.push(hash.to_string());
            match hash {
                "large" => Some(vec![0; SNAPSHOT_ICON_BYTES]),
                "missing" => None,
                _ => Some(hash.as_bytes().to_vec()),
            }
        });
        assert_eq!(reads, ["a", "large", "missing", "b"]);
        assert_eq!(
            icons,
            BTreeMap::from([("a".into(), "YQ==".into()), ("b".into(), "Yg==".into())])
        );
    }
}
