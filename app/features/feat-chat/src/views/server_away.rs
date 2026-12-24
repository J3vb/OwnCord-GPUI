//! Which servers in the background nothing comes from, and why (UI-172).

use std::sync::Arc;

use gpui::{App, SharedString};
use owncord_ui::{AwaySign, Key, Text, streamer};
use owncord_viewmodel::{Lost, ServerEntry, SessionEnd};

/// The sign on the icon of `entry`. The server `shown` has none: its state is
/// in the top bar and on its page.
pub(super) fn sign(entry: &ServerEntry, shown: Option<&Arc<str>>) -> Option<AwaySign> {
    if Some(&entry.key) == shown {
        return None;
    }
    match entry.ended {
        Some(SessionEnd::SignedOut | SessionEnd::Elsewhere) => Some(AwaySign::NeedsUser),
        Some(_) => Some(AwaySign::Offline),
        None if entry.certificate.is_some() => Some(AwaySign::NeedsUser),
        None => (entry.lost.is_some_and(Lost::is_offline)).then_some(AwaySign::Offline),
    }
}

/// What to say about `entry` while it has a sign.
pub(super) fn why(entry: &ServerEntry, cx: &App) -> SharedString {
    match entry.ended {
        None if entry.certificate.is_some() => Text::new(Key::TabCertificate),
        None => Text::new(Key::TabOffline),
        Some(SessionEnd::SignedOut) => Text::new(Key::TabSignedOut),
        // The title of the page a click opens.
        Some(end) => {
            let name = streamer::server_text(&entry.key, &entry.name, cx);
            Text::new(super::ended::title(end)).arg("server", name)
        }
    }
    .resolve()
}

#[cfg(test)]
mod tests {
    use owncord_viewmodel::ServerList;

    use super::*;

    fn entry(ended: Option<SessionEnd>, lost: Option<Lost>) -> ServerEntry {
        let mut list = ServerList::new();
        list.signed_in(
            "club",
            "Club",
            owncord_client::types::SessionId::new(1).unwrap(),
        );
        let mut entry = list.entries()[0].clone();
        (entry.ended, entry.lost) = (ended, lost);
        entry
    }

    /// Only what comes back by itself says so. Edge cases: a restart that is
    /// announced is no lost connection yet, and the server shown has no sign.
    #[gpui::test]
    fn a_sign_says_what_a_click_does(cx: &mut gpui::TestAppContext) {
        cx.update(owncord_ui::init);
        let why = |entry: &ServerEntry| cx.read(|cx| why(entry, cx));
        let now = std::time::Instant::now();
        let restart = entry(None, Some(Lost::Restarting { at: now }));
        assert_eq!(sign(&restart, None), None);
        let lost = entry(None, Some(Lost::Dialling));
        assert_eq!(sign(&lost, None), Some(AwaySign::Offline));
        assert_eq!(why(&lost), Text::new(Key::TabOffline).resolve());
        assert_eq!(sign(&lost, Some(&Arc::from("club"))), None);
        let out = entry(Some(SessionEnd::SignedOut), None);
        assert_eq!(sign(&out, None), Some(AwaySign::NeedsUser));
        assert_eq!(why(&out), Text::new(Key::TabSignedOut).resolve());
        let mut asks = entry(None, Some(Lost::Dialling));
        asks.certificate = Some(owncord_testserver::pending_cert("club", "BB", Some("AA")));
        assert_eq!(sign(&asks, None), Some(AwaySign::NeedsUser));
        assert_eq!(why(&asks), Text::new(Key::TabCertificate).resolve());
        let banned = entry(Some(SessionEnd::Banned), None);
        assert_eq!(sign(&banned, None), Some(AwaySign::Offline));
        assert_eq!(why(&banned).as_ref(), "You have been banned from Club");
    }
}
