//! The Moderation Center in place of the chat; the center itself is a plain
//! box here.

use feat_chat::ContentParts;
use gpui::AnyView;
use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
use owncord_viewmodel::{MainContent, Right};

use super::content::Posts;
use super::server_buttons::hold;
use super::*;

/// Its button is for moderators only, and a click on the channel the user
/// came from goes back to it.
#[gpui::test]
fn the_center_opens_from_its_button_and_any_channel_leaves_it(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|w, cx| {
        let parts = ContentParts::default().with(
            MainContent::Moderation,
            Rc::new(|_, _, cx| AnyView::from(cx.new(|_| Posts))),
        );
        shell.update(cx, |s, cx| s.set_content(parts, w, cx));
    });
    hold(&models, &mut vcx, 70, &[Right::MANAGE_MESSAGES]);
    assert!(vcx.debug_bounds("server-moderation").is_none());
    hold(&models, &mut vcx, 71, &[Right::MODERATE_MEMBERS]);

    click(&mut vcx, "server-moderation");
    assert!(vcx.debug_bounds("the-posts").is_some());
    assert!(vcx.debug_bounds("main-title").is_none(), "its own heading");
    assert!(vcx.debug_bounds("composer").is_none());
    assert_eq!(open_channel(&shell, &mut vcx), None);
    let panes = vcx.read_entity(&models, |m, cx| m.navigator.read(cx).visible_panes());
    assert_eq!((panes.main_channel, panes.main_at_bottom), (None, false));

    click(&mut vcx, "channel-1");
    assert!(vcx.debug_bounds("the-posts").is_none());
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));

    click(&mut vcx, "server-moderation");
    assert!(vcx.debug_bounds("the-posts").is_some());
    click(&mut vcx, "server-moderation");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));

    // A jump to a message of the channel behind it leaves it too.
    click(&mut vcx, "server-moderation");
    shell.update(&mut vcx, |s, cx| s.jump_to(ch(1), row_id(3), cx));
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));

    // The channel behind it is deleted: it stays, over the first one left.
    click(&mut vcx, "server-moderation");
    let channels = fixtures::channels();
    let channels = channels.iter().filter(|c| c.id != ch(1)).cloned().collect();
    apply(
        &models,
        &mut vcx,
        72,
        DeltaKind::ChannelTreeChanged { channels },
    );
    let channel = ch(1);
    apply(&models, &mut vcx, 73, DeltaKind::ChannelRemoved { channel });
    assert!(vcx.debug_bounds("the-posts").is_some());
    click(&mut vcx, "server-moderation");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
}

/// Purge Messages… is offered where the server says others' messages may be
/// deleted, and nowhere else.
#[gpui::test]
fn a_channel_is_purged_from_its_menu_by_right(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let menu =
        |vcx: &mut VisualTestContext, n| shell.read_with(vcx, |s, cx| s.channel_menu(ch(n), cx));
    let offered = |vcx: &mut VisualTestContext, n| has(&menu(vcx, n), "Purge messages…");
    assert!(!offered(&mut vcx, 2));
    let channels = fixtures::channels();
    let may = channels.iter().map(|c| {
        let mut c = (**c).clone();
        c.can_delete_others = Some(c.id == ch(2));
        Arc::new(c)
    });
    let kind = DeltaKind::ChannelTreeChanged {
        channels: may.collect(),
    };
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(80), vec![kind]), cx);
        });
    });
    assert!(!offered(&mut vcx, 1));
    let items = menu(&mut vcx, 2);
    choose(&mut vcx, &items, &["Purge messages…"]);
    assert_eq!(sent.server_calls.borrow().len(), 1);
    assert!(sent.server_calls.borrow()[0].starts_with("purge 2 "));
}
