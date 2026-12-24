//! What a moderator typed and did not send, when the center goes or the
//! place behind it changes.

use gpui::TestAppContext;
use owncord_client::moderation::ModerationError;
use owncord_client::types::{ChannelId, DeltaGroup, DeltaKind, Rev};
use owncord_viewmodel::Navigator;

use super::super::common::TestWindow as _;
use super::{Screen, screen, session};

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

impl Screen {
    fn go(&mut self, go: impl FnOnce(&mut Navigator)) {
        let navigator = self.models.read_with(&self.vcx, |m, _| m.navigator.clone());
        navigator.update(&mut self.vcx, |n, cx| {
            go(n);
            cx.notify();
        });
        self.vcx.run_until_parked();
    }

    /// Another place opens and the center after it, as a click on a
    /// notification and the Moderation button do.
    fn leave_and_return(&mut self) {
        self.go(|n| {
            n.open_channel(session(1), ch(2));
        });
        assert!(!self.shows("mod-close"));
        self.go(|n| {
            n.toggle_moderation();
        });
        self.center = (self.page).read_with(&self.vcx, |p, _| p.center().cloned().unwrap());
    }

    fn write_note(&mut self, text: &str) {
        self.open("mod-row-b");
        self.click("mod-note");
        self.vcx.simulate_input(text);
    }
}

/// Edge case: the text is there again, and what was read is not.
#[gpui::test]
fn a_half_written_note_waits_for_its_report(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.write_note("seen bef");
    s.leave_and_return();
    assert!(!s.shows("mod-note"), "no report is open");
    s.open("mod-row-b");
    s.click("mod-note");
    s.vcx.simulate_input("ore");
    s.click("mod-note-add");
    assert_eq!(s.api.calls()[0], "note b seen before");

    s.leave_and_return();
    s.open("mod-row-b");
    s.click("mod-note-add");
    assert!(s.shows("mod-note-error"), "it was sent");

    s.click("mod-tab-appeals");
    s.open("mod-row-x");
    s.click("mod-decision-note");
    s.vcx.simulate_input("fair point");
    s.leave_and_return();
    s.click("mod-tab-appeals");
    s.open("mod-row-x");
    s.click("mod-decision-1");
    s.click("mod-decide");
    assert_eq!(s.api.calls()[0], "decide x Overturn fair point");
}

/// Edge case: the answer comes when the center is closed or shows another
/// item.
#[gpui::test]
fn an_answer_after_the_item_was_left_still_counts(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.write_note("seen before");
    s.api.hold();
    s.click("mod-note-add");
    s.go(|n| {
        n.open_channel(session(1), ch(2));
    });
    s.api.release();
    s.leave_and_return();
    s.open("mod-row-b");
    s.click("mod-note-add");
    assert!(s.shows("mod-note-error"), "the note was sent");

    s.click("mod-note");
    s.vcx.simulate_input("again");
    s.api.fail_write(Some(ModerationError::Failed));
    s.api.hold();
    s.click("mod-note-add");
    s.click("mod-row-a");
    s.api.release();
    s.vcx.run_until_parked();
    let told = s.vcx.update(|_, cx| owncord_ui::toast::shown(cx).len());
    assert_eq!(told, 1, "the refusal is told");
    s.api.fail_write(None);
    s.open("mod-row-b");
    s.click("mod-note-add");
    assert_eq!(s.api.calls()[0], "note b again", "what was refused is kept");
}

/// Who may not moderate any more keeps nothing of it.
#[gpui::test]
fn a_half_written_note_goes_with_the_right(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.holds(&[1, 2]);
    s.write_note("seen before");
    s.holds(&[1]);
    assert!(!s.shows("mod-close"));
    s.holds(&[1, 2]);
    s.go(|n| {
        n.toggle_moderation();
    });
    s.open("mod-row-b");
    s.click("mod-note-add");
    assert!(s.shows("mod-note-error"));
}

/// The channel behind the center is deleted while a note is written.
#[gpui::test]
fn the_center_stays_when_the_channel_behind_it_goes(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.go(|n| {
        n.open_channel(session(1), ch(2));
        n.toggle_moderation();
    });
    s.center = s
        .page
        .read_with(&s.vcx, |p, _| p.center().cloned().unwrap());
    s.write_note("seen be");
    let gone = DeltaKind::ChannelRemoved { channel: ch(2) };
    let group = DeltaGroup::new(session(1), Rev(90), vec![gone]);
    (s.models).update(&mut s.vcx, |m, cx| m.apply_group(group, cx));
    assert!(s.shows("mod-title"));
    s.vcx.simulate_input("fore");
    s.click("mod-note-add");
    assert_eq!(s.api.calls()[0], "note b seen before");
}
