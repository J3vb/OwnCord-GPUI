//! The settings of a forum: what is written, sent and refused, and what
//! another manager changes meanwhile.

use gpui::{AppContext as _, TestAppContext, px, size};
use owncord_client::forums::ForumSettingsError;

use super::sample::{Forum, ideas};
use super::tag;

/// Tags are named, moved, added and removed, and go out as a whole with the
/// rules.
#[gpui::test]
fn a_managers_changes_go_out_as_a_whole(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(640.), px(700.)));
    f.set_forum(ideas(&[1, 2, 3]));
    let view = f.open_settings();
    f.click("forum-tag-down-0");
    f.click("forum-tag-remove-2");
    f.click("forum-tag-add");
    // The new tag's name has the focus; Enter saves.
    f.vcx.simulate_input("Bug");
    f.click("forum-require-tag");
    f.click("forum-archive");
    f.vcx.simulate_keystrokes("down down down enter");
    f.settle();
    assert!(f.vcx.read_entity(&view, |v, _| v.unsaved()).is_some());
    f.click("forum-settings-save");
    let sent = f.saved();
    assert_eq!(sent.len(), 1);
    let tags: Vec<_> = (sent[0].tags.iter())
        .map(|t| (t.id, t.name.as_str()))
        .collect();
    assert_eq!(
        tags,
        [
            (Some(tag(2)), "Event"),
            (Some(tag(1)), "Games"),
            (None, "Bug")
        ]
    );
    assert_eq!(
        (sent[0].require_tag, sent[0].auto_archive_minutes),
        (true, 4320)
    );
    assert!(f.seen("forum-settings-note") && !f.seen("forum-settings-error"));
}

/// What the server would refuse is said without asking it; a refusal keeps
/// what was written.
#[gpui::test]
fn a_wrong_tag_and_a_refusal_are_said(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(640.), px(700.)));
    f.set_forum(ideas(&[1]));
    let view = f.open_settings();
    f.click("forum-tag-add");
    f.click("forum-settings-save");
    assert!(f.seen("forum-settings-error") && f.saved().is_empty());
    f.vcx.simulate_input("Bug");
    f.settle();
    assert!(!f.seen("forum-settings-error"), "gone with the next letter");
    f.refuse(ForumSettingsError::Forbidden);
    f.vcx.simulate_keystrokes("enter");
    f.settle();
    assert_eq!(f.saved().len(), 1);
    assert!(f.seen("forum-settings-error") && f.seen("forum-tag-name-1"));
    assert!(f.vcx.read_entity(&view, |v, _| v.unsaved()).is_some());
}

/// Edge case: another manager adds a tag while this one writes one.
#[gpui::test]
fn another_managers_tag_comes_in_beside_ours(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(640.), px(700.)));
    f.set_forum(ideas(&[1]));
    let view = f.open_settings();
    f.click("forum-tag-add");
    f.vcx.simulate_input("Bu");
    f.set_forum(ideas(&[1, 2]));
    assert!(f.seen("forum-settings-note"));
    // The field that was being written in goes on.
    f.vcx.simulate_input("g");
    f.settle();
    f.click("forum-settings-save");
    let sent = f.saved();
    let names: Vec<_> = sent[0].tags.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Games", "Event", "Bug"]);
    let unsaved = |f: &mut Forum| f.vcx.read_entity(&view, |v, _| v.unsaved());
    assert_eq!(unsaved(&mut f), None, "the server took it");
    f.click("forum-tag-up-1");
    let first = unsaved(&mut f);
    f.click("forum-tag-up-2");
    assert!(
        first.is_some() && unsaved(&mut f) != first,
        "another change"
    );
}

/// The keyboard goes along with the tag it moves, and at an end to the
/// button that moves it back.
#[gpui::test]
fn the_keyboard_follows_the_tag_it_moves(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(640.), px(700.)));
    f.set_forum(ideas(&[1, 2, 3]));
    f.open_settings();
    let order = |f: &mut Forum| {
        f.click("forum-settings-save");
        let sent = f.saved();
        let ids = sent[0].tags.iter().map(|t| t.id.unwrap().get());
        ids.collect::<Vec<_>>()
    };
    // The third tag's name, then the button that moves it up.
    f.click("forum-tag-name-2");
    f.press("tab enter enter");
    assert_eq!(order(&mut f), [3, 1, 2]);
    f.press("enter");
    assert_eq!(order(&mut f), [1, 3, 2], "Move down has the keyboard");
    f.press("enter enter");
    assert_eq!(order(&mut f), [1, 3, 2], "down, then up again from the end");
}
