//! The popup of a message box with its stickers (UI-124), and the buttons at
//! the box's end (UI-125).

use feat_chat::ChatBar;
use feat_chat::views::expressions::PickerTab;
use owncord_client::types::{DeltaKind, StickerRow};

use super::*;

/// The server's stickers become `list`: (id, name, emoji).
pub(super) fn set(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    list: &[(i64, &str, Option<&str>)],
) {
    let stickers = (list.iter())
        .map(|(id, name, emoji)| {
            Arc::new(StickerRow {
                id: *id,
                name: Arc::from(*name),
                emoji: emoji.map(Arc::from),
                url: Arc::from(""),
            })
        })
        .collect();
    apply(models, vcx, rev, DeltaKind::StickersChanged { stickers });
}

fn shown(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.read_entity(shell, |s, cx| {
        let popup = s.expressions().unwrap().read(cx);
        popup.stickers().unwrap().read(cx).shown()
    })
}

const THREE: &[(i64, &str, Option<&str>)] = &[
    (1, "Cat", None),
    (2, "Dog", Some("\u{1F436}")),
    (3, "Doge", None),
];

/// Opens the stickers from the "+", under "Create a poll": these tests have
/// no uploads.
pub(super) fn open_stickers(vcx: &mut VisualTestContext) {
    click(vcx, "plus");
    vcx.simulate_keystrokes("down down enter");
    vcx.run_until_parked();
}

/// A pick goes out at once, past the text and with the reply; it leads the
/// recent ones after that. The search finds names and emoji.
#[gpui::test]
fn a_picked_sticker_is_sent_and_remembered(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set(&models, &mut vcx, 2, THREE);
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    vcx.simulate_input("typed");
    open_stickers(&mut vcx);
    assert_eq!(shown(&shell, &mut vcx), ["Cat", "Dog", "Doge"]);
    click(&mut vcx, "pick-sticker-1");
    {
        let sent = sent.stickers.borrow();
        assert_eq!((sent[0].0, &*sent[0].1), (ch(fixtures::GENERAL), "Dog"));
        assert_eq!(sent[0].2.unwrap().id, row_id(9));
    }
    assert!(vcx.debug_bounds("expression-popup").is_none());
    assert!(vcx.debug_bounds("reply-bar").is_none());
    assert_eq!(composer_text(&shell, &mut vcx), "typed");

    open_stickers(&mut vcx);
    assert_eq!(shown(&shell, &mut vcx), ["Dog", "Cat", "Dog", "Doge"]);
    vcx.simulate_input("dog");
    vcx.run_until_parked();
    assert_eq!(shown(&shell, &mut vcx), ["Dog", "Doge"]);
    vcx.simulate_keystrokes("down right enter");
    vcx.run_until_parked();
    assert_eq!(sent.stickers.borrow()[1].1, "Doge");
    assert!(sent.sends.borrow().is_empty());
}

/// What goes out from a thread shows there, as in a channel.
#[gpui::test]
fn a_sticker_sent_from_a_thread_shows_its_newest_replies(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set(&models, &mut vcx, 2, THREE);
    thread_delta(&models, &mut vcx, 3, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    super::threads::replies(&models, &mut vcx, 4, &fixtures::messages(50, 40));
    let at_end = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&models, |m, cx| {
            m.navigator.read(cx).visible_panes().thread_at_bottom
        })
    };
    assert!(at_end(&mut vcx));
    let position = bounds(&mut vcx, "thread-panel").center();
    vcx.simulate_event(gpui::ScrollEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(900.))),
        ..Default::default()
    });
    vcx.run_until_parked();
    assert!(!at_end(&mut vcx));
    click(&mut vcx, "thread-plus");
    vcx.simulate_keystrokes("down down enter");
    vcx.run_until_parked();
    click(&mut vcx, "pick-sticker-1");
    assert_eq!(sent.stickers.borrow()[0].0, ch(50));
    assert!(at_end(&mut vcx));
}

/// The open tab follows the server: a removed sticker goes, also from the
/// recent ones; with none left it says so.
#[gpui::test]
fn the_open_tab_follows_the_server(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set(&models, &mut vcx, 2, THREE);
    open_stickers(&mut vcx);
    click(&mut vcx, "pick-sticker-1");
    open_stickers(&mut vcx);
    assert_eq!(shown(&shell, &mut vcx).len(), 4);
    set(&models, &mut vcx, 3, &THREE[..1]);
    assert_eq!(shown(&shell, &mut vcx), ["Cat"]);
    vcx.simulate_input("zebra");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("stickers-no-match").is_some());
    set(&models, &mut vcx, 4, &[]);
    assert!(vcx.debug_bounds("stickers-none").is_some());
    let tab = vcx.read_entity(&shell, |s, cx| s.expressions().unwrap().read(cx).tab());
    assert_eq!(tab, PickerTab::Stickers);
}

/// A sticker the client does not take says why and is not remembered.
#[gpui::test]
fn a_refused_sticker_says_why(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set(&models, &mut vcx, 2, THREE);
    sent.reject.set(Some(SendRejected::Full));
    open_stickers(&mut vcx);
    click(&mut vcx, "pick-sticker-0");
    assert!(vcx.debug_bounds("composer-refused").is_some());
    sent.reject.set(None);
    open_stickers(&mut vcx);
    assert_eq!(shown(&shell, &mut vcx).len(), 3, "no recent one");
}

/// Each button opens its own tab and closes it again; the arrow keys change
/// the tab in the tab row; a button switched off is not drawn.
#[gpui::test]
fn the_buttons_open_their_tabs(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let tab = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| Some(s.expressions()?.read(cx).tab()))
    };
    open_stickers(&mut vcx);
    assert_eq!(tab(&mut vcx), Some(PickerTab::Stickers));
    click(&mut vcx, "emoji-button");
    assert_eq!(tab(&mut vcx), Some(PickerTab::Emoji));
    click(&mut vcx, "emoji-button");
    assert_eq!(tab(&mut vcx), None);
    vcx.simulate_input("a");
    let text = composer_text(&shell, &mut vcx);
    assert_eq!(text, "a", "the box has the keys");

    click(&mut vcx, "emoji-button");
    // From the search back to the tab row.
    for (key, then) in [
        ("shift-tab", PickerTab::Emoji),
        ("left", PickerTab::Stickers),
        ("end", PickerTab::Emoji),
        ("home", PickerTab::Stickers),
    ] {
        vcx.simulate_keystrokes(key);
        vcx.run_until_parked();
        assert_eq!(tab(&mut vcx), Some(then), "{key}");
    }
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(tab(&mut vcx), None);

    let bar = ChatBar {
        stickers: false,
        ..ChatBar::default()
    };
    vcx.update(|_, cx| bar.set(cx));
    vcx.run_until_parked();
    open_stickers(&mut vcx);
    assert_eq!(tab(&mut vcx), None, "the row is gone");
    assert!(vcx.debug_bounds("emoji-button").is_some());
}

/// The Send button does what Enter does, and nothing for an empty box.
#[gpui::test]
fn the_send_button_sends(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    click(&mut vcx, "send-button");
    vcx.simulate_input("  ");
    click(&mut vcx, "send-button");
    assert!(sent.sends.borrow().is_empty());
    vcx.simulate_input("hello");
    click(&mut vcx, "send-button");
    assert_eq!(sent.sends.borrow()[0].2.trim(), "hello");
    assert_eq!(composer_text(&shell, &mut vcx), "");
    vcx.simulate_input("again");
    assert_eq!(
        composer_text(&shell, &mut vcx),
        "again",
        "the box has the keys"
    );
}
