//! The import of what the current client keeps on this PC: its servers, pins
//! and settings.

use std::sync::{Arc, Mutex, PoisonError};

use feat_connect::{ImportDone, ImportRowState, ImportServer};
use gpui::{App, SharedString, Task, WeakEntity};
use owncord_client::import::{Found, ImportIssue, ImportPart, ImportSource, ImportTarget};
use owncord_client::{ClientHandle, ProfileStore, SavedServer};
use owncord_viewmodel::Layout;

/// The import: its offer, and what it found.
#[derive(Clone, Default)]
pub(super) struct Import {
    /// Where an import goes; `None` turns the import off (tests).
    pub(super) target: Option<ImportTarget>,
    /// The current client's servers, as the last offer listed them.
    offered: Arc<Mutex<Option<Vec<SavedServer>>>>,
    /// What the last import read, for the text that waits for a sign-in.
    pub(super) found: Arc<Mutex<Option<Found>>>,
    /// Where an import arranges its servers (none in tests).
    pub(super) layout: Option<WeakEntity<Layout>>,
}

impl Import {
    /// An import that goes to `target`.
    pub(super) fn to(target: ImportTarget) -> Self {
        Self {
            target: Some(target),
            ..Self::default()
        }
    }

    /// Reads the current client's servers, one small file; the rest waits
    /// for [`Self::run`].
    pub(super) fn offer(&self, cx: &App) -> Task<Vec<ImportServer>> {
        if self.target.is_none() {
            return Task::ready(Vec::new());
        }
        let slot = Arc::clone(&self.offered);
        cx.background_executor().spawn(async move {
            let servers = ImportSource::discover()
                .map(|s| s.servers())
                .unwrap_or_default();
            let offer = servers.iter().map(import_server).collect();
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(servers);
            offer
        })
    }

    /// Whether the user imported or declined before.
    pub(super) fn answered(&self) -> bool {
        self.target.as_ref().is_none_or(ImportTarget::answered)
    }

    /// Imports the servers of the last [`Self::offer`] with all else the
    /// import takes, read off the UI thread; `None` when none was made. A
    /// client that is gone since still gives the servers the user saw.
    pub(super) fn run(
        &self,
        profiles: Arc<ProfileStore>,
        client: ClientHandle,
        cx: &App,
    ) -> Task<Option<ImportDone>> {
        let offered = self.offered.lock().unwrap_or_else(PoisonError::into_inner);
        let (Some(target), Some(offered)) = (self.target.clone(), offered.clone()) else {
            return Task::ready(None);
        };
        let read = cx.background_executor().spawn(async move {
            match ImportSource::discover() {
                Some(source) => source.read_offered(offered),
                None => Found {
                    servers: offered,
                    ..Found::default()
                },
            }
        });
        let this = self.clone();
        cx.spawn(async move |cx| {
            let found = read.await;
            Some(cx.update(|cx| this.take_over(&target, found, &profiles, &client, cx)))
        })
    }

    /// Saves what the import `found` and says what came of it.
    pub(super) fn take_over(
        &self,
        target: &ImportTarget,
        found: Found,
        profiles: &ProfileStore,
        client: &ClientHandle,
        cx: &mut App,
    ) -> ImportDone {
        let before: Vec<String> = profiles.list().into_iter().map(|s| s.key).collect();
        let report = target.apply(&found);
        crate::follow::notifications::levels_changed(cx);
        client.peer_volumes_imported();
        let added = &report.servers.added_keys;
        let mut done = import_rows(&found.servers, &before, added);
        done.pins_missed = pins_missed(&report.issues);
        let arranged = self.arrange(&found, &before, added, cx);
        done.settings = report.settings + usize::from(arranged);
        *self.found.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
        done
    }

    /// The server `key` left the saved list: the text left unsent there is
    /// not waited for any more.
    pub(super) fn forget_drafts(&self, key: &str) {
        if let Some(target) = &self.target {
            target.forget_drafts(key);
        }
    }

    /// The user wants no import.
    pub(super) fn decline(&self) {
        if let Some(target) = &self.target {
            target.decline();
        }
    }
}

fn import_server(s: &SavedServer) -> ImportServer {
    ImportServer {
        key: SharedString::from(s.key.clone()),
        name: SharedString::from(s.name.clone()),
        address: SharedString::from(s.address.clone()),
    }
}

/// Whether any certificate or voice pins were not read or not kept.
fn pins_missed(issues: &[(ImportPart, ImportIssue)]) -> bool {
    issues
        .iter()
        .any(|(part, _)| matches!(part, ImportPart::CertPins | ImportPart::PeerPins))
}

/// Each offered server and what the import did with it: added, already
/// saved before, or neither (the list was full or not saved this run).
fn import_rows(offered: &[SavedServer], before: &[String], added: &[String]) -> ImportDone {
    let rows = offered
        .iter()
        .map(|s| {
            let state = if added.contains(&s.key) {
                ImportRowState::Imported
            } else if before.contains(&s.key) {
                ImportRowState::AlreadyHere
            } else {
                ImportRowState::Skipped
            };
            (import_server(s), state)
        })
        .collect();
    ImportDone {
        rows,
        pins_missed: false,
        settings: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_rows_mark_each_offered_server() {
        let server = |key: &str| SavedServer {
            key: key.into(),
            address: key.into(),
            name: key.into(),
            username: String::new(),
            last_connected: None,
            accounts: Vec::new(),
            remembered: None,
            session_only: false,
            auto_login: false,
            external_content: None,
            own_name: String::new(),
            icon: None,
            epoch: None,
        };
        let offered = [server("a"), server("b"), server("c")];
        let done = import_rows(&offered, &["a".into()], &["b".into()]);
        let states: Vec<_> = done
            .rows
            .iter()
            .map(|(s, st)| (s.key.to_string(), *st))
            .collect();
        assert_eq!(
            states,
            vec![
                ("a".into(), ImportRowState::AlreadyHere),
                ("b".into(), ImportRowState::Imported),
                ("c".into(), ImportRowState::Skipped),
            ]
        );
        assert_eq!(done.count(ImportRowState::Imported), 1);
    }

    #[test]
    fn only_pin_issues_mark_the_import_short() {
        assert!(!pins_missed(&[]));
        assert!(!pins_missed(&[(
            ImportPart::Servers,
            ImportIssue::Unreadable
        )]));
        assert!(pins_missed(&[(
            ImportPart::CertPins,
            ImportIssue::Unreadable
        )]));
        assert!(pins_missed(&[(
            ImportPart::PeerPins,
            ImportIssue::NotSaved
        )]));
    }
}
