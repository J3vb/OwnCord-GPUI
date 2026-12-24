//! Pin to Top in the channel menu and the Pinned group of the sidebar
//! (D-239).

use owncord_client::types::{
    ActionOutcome, DeltaGroup, DeltaKind, Rev, ServerPolicies, WsErrorCode,
};
use owncord_viewmodel::GroupKey;

use super::*;

/// The server keeps pins, and these are the viewer's.
fn pin(vcx: &mut VisualTestContext, models: &Entity<ViewModels>, rev: u64, ids: &[i64]) {
    let mut policies = ServerPolicies::default();
    policies.sidebar_pins = true;
    let kinds = vec![
        DeltaKind::PoliciesChanged {
            policies: Arc::new(policies),
        },
        DeltaKind::SidebarPinsChanged {
            channels: ids.iter().copied().map(ch).collect(),
        },
    ];
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(rev), kinds), cx);
        });
    });
    vcx.run_until_parked();
}

/// The menu asks the server and the row moves with its answer only: pinned
/// channels stand under Pinned in pin order, voice ones too, and leave
/// their category. A pin of a DM or of a channel out of reach draws nothing.
#[gpui::test]
fn a_pinned_channel_moves_to_the_pinned_group(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let menu =
        |vcx: &mut VisualTestContext, id| shell.read_with(vcx, |s, cx| s.channel_menu(ch(id), cx));
    pin(&mut vcx, &models, 50, &[99, 100]);
    assert!(vcx.debug_bounds("category-pinned").is_none());

    let items = menu(&mut vcx, 3);
    assert_eq!(
        labels(&items),
        [
            "#music",
            "Mark as read",
            "Pin to top",
            "Mute channel",
            "Notification settings",
            "Copy link"
        ]
    );
    assert_eq!(
        labels(&menu(&mut vcx, 10)),
        ["Lounge", "Open chat", "Pin to top"]
    );
    sent.sidebar_pin_outcome.set(Some(ActionOutcome::Done));
    choose(&mut vcx, &items, &["Pin to top"]);
    assert_eq!(sent.sidebar_pins.borrow().as_slice(), [(ch(3), true)]);
    assert!(
        vcx.debug_bounds("category-pinned").is_none(),
        "not before the list"
    );

    pin(&mut vcx, &models, 51, &[10, 99, 3]);
    let names = ["category-pinned", "channel-10", "channel-3", "channel-1"];
    let tops = names.map(|n| bounds(&mut vcx, n).top());
    assert!(tops.is_sorted(), "{tops:?}");
    assert!(bounds(&mut vcx, "category-cat:1").top() > tops[2]);

    // The row's own menu, through the right click a voice row now answers.
    right_click(&mut vcx, "channel-10");
    vcx.simulate_keystrokes("down down enter");
    vcx.run_until_parked();
    assert_eq!(sent.sidebar_pins.borrow().last(), Some(&(ch(10), false)));
    assert!(vcx.update(|_, cx| owncord_ui::toast::shown(cx)).is_empty());
}

/// The Pinned group folds and reads as a category does, the channel keys
/// follow the order on screen, and Ctrl+K keeps a channel's own category.
#[gpui::test]
fn the_pinned_group_works_as_a_category(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    pin(&mut vcx, &models, 50, &[4, 3]);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));

    let first = vcx.read_entity(&shell, |s, cx| s.jump_results(cx).first().cloned());
    let first = first.unwrap();
    assert_eq!(
        (first.label.as_ref(), first.detail.as_deref()),
        ("photos", Some("Text Channels"))
    );
    vcx.simulate_keystrokes("alt-up");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(3)));
    vcx.simulate_keystrokes("alt-up");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(4)));

    vcx.update(|_, cx| fixtures::set_unread(&models, session(), 3, 2, 0, cx));
    let menu = shell.read_with(&vcx, |s, cx| s.category_menu(&GroupKey::Pinned, cx));
    choose(&mut vcx, &menu, &["Mark category as read"]);
    assert_eq!(sent.marks_read.borrow().as_slice(), [vec![ch(3)]]);
    vcx.update(|_, cx| fixtures::set_unread(&models, session(), 3, 0, 0, cx));
    click(&mut vcx, "category-pinned");
    assert!(vcx.debug_bounds("channel-3").is_none());
    assert!(vcx.debug_bounds("channel-4").is_some(), "the open one");
    vcx.simulate_keystrokes("alt-down alt-down alt-down");
    assert_eq!(
        open_channel(&shell, &mut vcx),
        Some(ch(1)),
        "general, games and round again"
    );
}

/// A pin the server refuses, or never answers, leaves the list and says so.
#[gpui::test]
fn a_channel_pin_that_failed_says_so(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    pin(&mut vcx, &models, 50, &[2]);
    let mut try_menu = |id, entry, outcome| {
        sent.sidebar_pin_outcome.set(outcome);
        let items = shell.read_with(&vcx, |s, cx| s.channel_menu(ch(id), cx));
        choose(&mut vcx, &items, &[entry]);
        let said = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
        said.last().map(|t| t.message.clone())
    };
    let refused = |code| Some(ActionOutcome::Refused(Some(code)));
    assert_eq!(
        try_menu(3, "Pin to top", refused(WsErrorCode::BadRequest)).as_deref(),
        Some("You can't pin more channels. Unpin one first.")
    );
    assert_eq!(
        try_menu(3, "Pin to top", None).as_deref(),
        Some("Couldn't pin the channel. Try again.")
    );
    assert_eq!(
        try_menu(2, "Unpin", refused(WsErrorCode::BadRequest)).as_deref(),
        Some("Couldn't unpin the channel. It is still pinned. Try again.")
    );
    assert!(vcx.debug_bounds("category-pinned").is_some());
}
