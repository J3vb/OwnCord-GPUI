//! What the menu of a message starts with, and the message it is for
//! (UI-175).

use super::*;
use owncord_client::types::{DeltaGroup, DeltaKind, Reaction, ReactionAction, Rev};

use super::row_keys::press;

fn drawn(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

fn lit(vcx: &mut VisualTestContext) -> bool {
    drawn(vcx, "menu-lit")
}

fn general() -> ChannelId {
    ch(fixtures::GENERAL)
}

/// A press on a reaction gives it to the message and the menu is gone.
#[gpui::test]
fn one_click_in_the_menu_gives_the_reaction(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    right_click(&mut vcx, "message-row-9");
    let (about, tiles) = (
        bounds(&mut vcx, "menu-about"),
        bounds(&mut vcx, "menu-tiles"),
    );
    assert!(about.bottom() <= tiles.top(), "{about:?} {tiles:?}");
    // The line goes to the edges of the menu, the reactions to its padding.
    let edges = (tiles.left() - about.left(), about.right() - tiles.right());
    assert_eq!(edges, (px(4.), px(4.)));
    assert!(!drawn(&mut vcx, "menu-tile-3"), "three of them");
    click(&mut vcx, "menu-tile-1");
    assert_eq!(
        *sent.actions.borrow(),
        [(
            general(),
            row_id(9),
            react("\u{2764}\u{FE0F}", ReactionAction::Add)
        )]
    );
    assert!(!drawn(&mut vcx, "menu-tiles"), "the menu closed");
    assert!(!lit(&mut vcx));
    assert!(vcx.read_entity(&shell, |s, _| s.reaction_picker().is_none()));
}

/// One that the viewer gave already is taken back.
#[gpui::test]
fn a_reaction_of_the_viewer_is_taken_back(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[9]).clone();
    row.reactions = vec![Reaction {
        emoji: "\u{1F44D}".into(),
        count: 2,
        me: true,
    }]
    .into();
    let kind = DeltaKind::MessageReplaced {
        window: WindowKey(general()),
        row: Arc::new(row),
    };
    apply(&models, &mut vcx, 2, kind);
    right_click(&mut vcx, "message-row-9");
    click(&mut vcx, "menu-tile-0");
    assert_eq!(
        *sent.actions.borrow(),
        [(
            general(),
            row_id(9),
            react("\u{1F44D}", ReactionAction::Remove)
        )]
    );
}

/// The message is lit while its menu is open, however that was opened, and
/// no longer than that.
#[gpui::test]
fn the_message_stays_lit_while_its_menu_is_open(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let around = |vcx: &mut VisualTestContext, row| {
        let (line, row) = (bounds(vcx, "menu-lit"), bounds(vcx, row));
        assert!((line.top() - row.top()).abs() <= px(1.), "{line:?} {row:?}");
        assert!((line.bottom() - row.bottom()).abs() <= px(1.));
    };
    assert!(!lit(&mut vcx));
    right_click(&mut vcx, "message-row-9");
    around(&mut vcx, "message-row-9");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!lit(&mut vcx), "after a right click");

    hover(&mut vcx, "message-row-7");
    click(&mut vcx, "hover-more");
    hover(&mut vcx, "composer");
    around(&mut vcx, "message-row-7");
    // A right click on another message moves it along.
    right_click(&mut vcx, "message-row-9");
    around(&mut vcx, "message-row-9");
    let beside = bounds(&mut vcx, "message-row-7").origin + gpui::point(px(4.), px(4.));
    vcx.simulate_click(beside, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(!lit(&mut vcx), "after a press elsewhere");
    click(&mut vcx, "composer");

    for keys in ["shift-tab enter", "shift-f10"] {
        press(&mut vcx, keys);
        around(&mut vcx, "message-row-11");
        press(&mut vcx, "escape");
        assert!(!lit(&mut vcx), "after {keys}");
    }
}

/// Up and down pass the reactions as one line; left and right stop at the
/// ends, and Enter gives the one the keyboard is on.
#[gpui::test]
fn the_keyboard_gives_a_reaction(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let given = |sent: &Sent| -> Vec<String> {
        (sent.actions.borrow().iter())
            .map(|(_, _, action)| match action {
                MessageAction::React { emoji, .. } => emoji.to_string(),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    press(
        &mut vcx,
        "shift-tab up enter down right right right left enter",
    );
    assert_eq!(given(&sent), ["\u{2764}\u{FE0F}"]);
    assert!(!drawn(&mut vcx, "menu-tiles"));
    // Two lines down is Add Reaction, and up from there the row again.
    press(&mut vcx, "enter down down up enter");
    assert_eq!(given(&sent).len(), 2);
    press(&mut vcx, "enter down down right enter");
    assert_eq!(given(&sent).len(), 2, "the arrows are the row's only on it");
    assert!(vcx.read_entity(&shell, |s, _| s.reaction_picker().is_some()));
}

/// Without the right to react the menu has no reactions, and still says
/// whose message it is.
#[gpui::test]
fn no_reactions_in_the_menu_where_they_cannot_be_given(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let channels = (fixtures::channels().iter())
        .map(|c| {
            let mut c = (**c).clone();
            c.can_react = Some(false);
            Arc::new(c)
        })
        .collect();
    let tree = DeltaKind::ChannelTreeChanged { channels };
    vcx.update(|_, cx| {
        let group = DeltaGroup::new(session(), Rev(5), vec![tree]);
        models.update(cx, |m, cx| m.apply_group(group, cx));
    });
    vcx.run_until_parked();
    right_click(&mut vcx, "message-row-9");
    bounds(&mut vcx, "menu-about");
    assert!(!drawn(&mut vcx, "menu-tiles"));
}
