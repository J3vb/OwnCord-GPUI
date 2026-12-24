//! What the sign-in screen says about saved files that did not load.

use feat_connect::SavedFileNotice;
use gpui::SharedString;
use owncord_client::persistence::{LoadIssue, LoadProblem, SavedDoc};

/// The sign-in screen's notice for a saved file that did not load. Files the
/// app runs without are only named once a server shows (`saved_files`).
pub(super) fn notice(p: &LoadProblem) -> Option<SavedFileNotice> {
    let path = SharedString::from(p.path.display().to_string());
    Some(match (p.doc, p.issue) {
        (
            SavedDoc::NotifyChoices
            | SavedDoc::Layout
            | SavedDoc::Volumes
            | SavedDoc::TrustedSites
            | SavedDoc::Themes
            | SavedDoc::Games,
            _,
        ) => return None,
        (SavedDoc::Folders, _) => SavedFileNotice::FolderUnusable(path),
        (_, LoadIssue::Newer) => SavedFileNotice::Newer(path),
        (SavedDoc::Pins, LoadIssue::Unreadable) => SavedFileNotice::PinsUnreadable(path),
        (SavedDoc::Servers, LoadIssue::Unreadable) => SavedFileNotice::ServersUnreadable(path),
        // Voice stays off this run (D-53); sign-in still works.
        (SavedDoc::IdentityPins, LoadIssue::Unreadable) => {
            SavedFileNotice::VoicePinsUnreadable(path)
        }
        (SavedDoc::Settings, LoadIssue::Unreadable) => SavedFileNotice::SettingsUnreadable(path),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sign-in screen names each saved file that a sign-in is about:
    /// unreadable voice peer pins with a notice that leaves sign-in on. The
    /// others wait for a server.
    #[test]
    fn every_unreadable_saved_file_has_a_notice() {
        let named = |doc, issue| {
            notice(&LoadProblem {
                doc,
                issue,
                path: std::path::PathBuf::from("/data/f.json"),
            })
        };
        assert_eq!(named(SavedDoc::Layout, LoadIssue::Newer), None);
        let at = |doc, issue| named(doc, issue).unwrap();
        let path = SharedString::from("/data/f.json");
        let voice = at(SavedDoc::IdentityPins, LoadIssue::Unreadable);
        assert_eq!(voice, SavedFileNotice::VoicePinsUnreadable(path.clone()));
        assert!(!voice.blocks_sign_in());
        assert_eq!(
            at(SavedDoc::Pins, LoadIssue::Unreadable),
            SavedFileNotice::PinsUnreadable(path.clone())
        );
        assert_eq!(
            at(SavedDoc::Servers, LoadIssue::Unreadable),
            SavedFileNotice::ServersUnreadable(path.clone())
        );
        assert_eq!(
            at(SavedDoc::IdentityPins, LoadIssue::Newer),
            SavedFileNotice::Newer(path)
        );
    }
}
