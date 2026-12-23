//! The Moderation Center in place of the chat; the center itself is a plain
//! box here.

use feat_chat::ContentParts;
use gpui::AnyView;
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
    assert!(vcx.debug_bounds("server-buttons").is_none());
    hold(&models, &mut vcx, 71, &[Right::MODERATE_MEMBERS]);

    click(&mut vcx, "server-buttons");
    assert!(vcx.debug_bounds("the-posts").is_some());
    assert!(vcx.debug_bounds("main-title").is_none(), "its own heading");
    assert!(vcx.debug_bounds("composer").is_none());
    assert_eq!(open_channel(&shell, &mut vcx), None);
    let panes = vcx.read_entity(&models, |m, cx| m.navigator.read(cx).visible_panes());
    assert_eq!((panes.main_channel, panes.main_at_bottom), (None, false));

    click(&mut vcx, "channel-1");
    assert!(vcx.debug_bounds("the-posts").is_none());
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));

    click(&mut vcx, "server-buttons");
    assert!(vcx.debug_bounds("the-posts").is_some());
    click(&mut vcx, "server-buttons");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));

    // A jump to a message of the channel behind it leaves it too.
    click(&mut vcx, "server-buttons");
    shell.update(&mut vcx, |s, cx| s.jump_to(ch(1), row_id(3), cx));
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));
}
