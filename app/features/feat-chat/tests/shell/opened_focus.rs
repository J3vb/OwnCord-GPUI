//! Where the keyboard goes when a conversation opens by itself.

use super::categories::{LIST, categories};
use super::server_buttons::hold;
use super::*;
use owncord_client::types::{ChannelOp, DeltaKind};
use owncord_viewmodel::{Right, SettingsTab};

fn typed(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> String {
    vcx.read_entity(shell, |s, cx| s.composer().value(cx).to_string())
}

/// Opens the dialog that makes a channel, with "pl" typed in it.
fn dialog(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) {
    hold(models, vcx, 70, &[Right::MANAGE_CHANNELS]);
    categories(models, vcx, 71, LIST);
    let header = bounds(vcx, "category-cat:1").center();
    vcx.simulate_mouse_move(header, None, Modifiers::none());
    click(vcx, "create-channel-cat:1");
    vcx.simulate_input("pl");
}

/// The open channel is deleted under a dialog: another one opens, what is
/// typed stays in the dialog, and the message box gets the focus after it.
#[gpui::test]
fn a_channel_that_opens_by_itself_leaves_the_dialog_the_keyboard(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    click(&mut vcx, "channel-2");
    dialog(&models, &mut vcx);
    let gone = DeltaKind::ChannelRemoved { channel: ch(2) };
    apply(&models, &mut vcx, 72, gone);
    assert_ne!(
        open_channel(&shell, &mut vcx),
        Some(ch(2)),
        "another opened"
    );
    vcx.simulate_input("ans");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let asked = sent.managed.take();
    let [ChannelOp::CreateChannel(new)] = asked.as_slice() else {
        panic!("{asked:?}");
    };
    assert_eq!(new.name, "plans");
    assert_eq!(typed(&shell, &mut vcx), "");
    vcx.simulate_input("hi");
    assert_eq!(typed(&shell, &mut vcx), "hi", "the dialog closed");
}

/// The same when what opens is a forum, which has no message box.
#[gpui::test]
fn a_forum_that_opens_by_itself_leaves_the_dialog_the_keyboard(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    super::content::draw_posts(&shell, &mut vcx);
    click(&mut vcx, "channel-2");
    dialog(&models, &mut vcx);
    apply(&models, &mut vcx, 72, super::content::with_forum());
    assert!(vcx.debug_bounds("the-posts").is_some());
    vcx.simulate_input("ans");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let asked = sent.managed.take();
    let [ChannelOp::CreateChannel(new)] = asked.as_slice() else {
        panic!("{asked:?}");
    };
    assert_eq!(new.name, "plans");
}

/// The same under the settings window.
#[gpui::test]
fn a_channel_that_opens_by_itself_leaves_settings_the_keyboard(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    click(&mut vcx, "channel-2");
    // A field stands in for the one in the settings window.
    vcx.simulate_keystrokes("ctrl-k");
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_settings(SettingsTab::Appearance);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    let gone = DeltaKind::ChannelRemoved { channel: ch(2) };
    apply(&models, &mut vcx, 72, gone);
    assert_ne!(
        open_channel(&shell, &mut vcx),
        Some(ch(2)),
        "another opened"
    );
    vcx.simulate_input("theme");
    assert_eq!(typed(&shell, &mut vcx), "");
}

/// A direct message that opens under a dialog gets the focus after it, not
/// what had it before.
#[gpui::test]
fn the_focus_goes_to_what_opened_under_the_dialog(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    dialog(&models, &mut vcx);
    vcx.update(|_, cx| {
        let dm = fixtures::dm(100, "ann", 2, "hello");
        fixtures::set_dms(&models, session(), vec![dm], cx);
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            assert!(n.open_dm_popup(ch(100)));
            cx.notify();
        });
    });
    vcx.run_until_parked();
    let popup = |vcx: &mut VisualTestContext| {
        let dock = vcx.read_entity(&shell, |s, _| s.dock().clone());
        vcx.read_entity(&dock, |d, cx| d.composer().value(cx).to_string())
    };
    vcx.simulate_input("ans");
    assert_eq!(popup(&mut vcx), "");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    vcx.simulate_input("hi");
    assert_eq!(popup(&mut vcx), "hi");
}
