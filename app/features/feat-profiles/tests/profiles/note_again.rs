//! When the note of a profile that is already there is read once more.

use std::time::Instant;

use gpui::TestAppContext;
use owncord_client::PrivacyError;
use owncord_client::types::{AttemptId, ConnectionState};

use super::{Asked, Bench, READ_TAKES, SAVE_PAUSE, person, session};

impl Bench {
    fn server_has(&self, note: Result<&str, PrivacyError>) {
        *self.fake.stored.borrow_mut() = note.map(Into::into);
    }

    fn docked_text(&mut self) -> String {
        let editor = self.docked_note();
        self.vcx.update(|_, cx| editor.value(cx).to_string())
    }

    fn connection(&mut self, state: &ConnectionState) {
        self.vcx.update(|_, cx| {
            let servers = self.models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                assert!(s.set_state(session(), state));
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
    }

    fn reconnect(&mut self) {
        self.connection(&ConnectionState::Reconnecting {
            failures: 1,
            retry_at: Instant::now(),
            why: None,
            can_retry_now: true,
        });
        self.connection(&ConnectionState::Connected {
            attempt: AttemptId(2),
            restart_at: None,
        });
    }
}

/// The panel beside a direct message is hidden and shown, or another
/// conversation is opened in between. Edge case: what is typed and not saved
/// yet stays.
#[gpui::test]
fn the_panel_reads_the_note_again_when_it_is_back(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.server_has(Err(PrivacyError::RateLimited));
    b.dock(2);
    b.wait(READ_TAKES);
    assert!(b.drawn("profile-note-problem"));

    b.server_has(Ok("likes tea"));
    b.dock(2);
    b.wait(READ_TAKES);
    assert_eq!(b.docked_text(), "", "it was on screen all along");
    b.set_panel(None);
    b.dock(2);
    b.wait(READ_TAKES);
    assert_eq!(b.docked_text(), "likes tea");
    assert!(!b.drawn("profile-note-problem"));

    b.server_has(Ok("likes coffee"));
    let editor = b.docked_note();
    b.vcx.update(|w, cx| editor.focus(w, cx));
    b.vcx.simulate_input("!");
    b.set_panel(None);
    b.dock(2);
    b.wait(READ_TAKES);
    assert_eq!(b.docked_text(), "likes tea!");
    b.wait(SAVE_PAUSE);
    let saved = Asked::Note(person(2), "likes tea!".into());
    assert_eq!(b.asked(), [saved]);

    b.set_panel(None);
    b.dock(2);
    b.wait(READ_TAKES);
    assert_eq!(b.docked_text(), "likes coffee", "from another device");
    b.wait(SAVE_PAUSE);
    assert_eq!(b.asked().len(), 1, "reading saves nothing");
}

/// The card and the panel. Edge case: a read that fails then leaves the note
/// that is there.
#[gpui::test]
fn the_note_is_read_again_after_a_reconnect(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.server_has(Err(PrivacyError::RateLimited));
    b.dock(2);
    b.open(2);
    b.wait(READ_TAKES);
    b.server_has(Ok("met in Ghent"));
    b.reconnect();
    b.wait(READ_TAKES);
    assert_eq!(b.docked_text(), "met in Ghent");
    assert_eq!(b.note_text(), "met in Ghent");

    b.server_has(Err(PrivacyError::RateLimited));
    b.reconnect();
    b.wait(READ_TAKES);
    assert_eq!(b.note_text(), "met in Ghent");
    assert!(!b.drawn("profile-note-problem"));
    b.type_note("!");
    b.wait(SAVE_PAUSE);
    assert_eq!(b.asked().len(), 1, "it can still be changed");
}

/// Typed while the connection was down: it goes out once that is back. Edge
/// case: the profile closed before the save failed, so a toast says it.
#[gpui::test]
fn a_note_typed_during_a_drop_is_saved_after_it(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.server_has(Ok("met"));
    b.open(2);
    b.wait(READ_TAKES);
    b.fake.refuse.set(true);
    b.type_note("!");
    b.wait(SAVE_PAUSE);
    assert!(b.drawn("profile-note-problem"));
    b.fake.refuse.set(false);
    b.reconnect();
    b.wait(READ_TAKES);
    let saved = Asked::Note(person(2), "met!".into());
    assert_eq!(b.asked(), [saved.clone(), saved]);
    assert!(!b.drawn("profile-note-problem"));
    assert_eq!(b.note_text(), "met!");

    b.fake.refuse.set(true);
    b.type_note("?");
    b.vcx.simulate_keystrokes("escape");
    b.vcx.run_until_parked();
    let toasts = b.vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    let said = toasts.last().expect("a toast").message.to_string();
    assert!(said.starts_with("Couldn't save your note about "), "{said}");
}
