//! What the dialogs about channels and invites do with what was typed when
//! something outside them happens.

use owncord_client::types::ChannelOp;
use owncord_viewmodel::{GroupKey, Right};

use super::categories::{LIST, cat, categories};
use super::server_buttons::hold;
use super::*;

const GAMES: i64 = 2;
const ALL: &[Right] = &[Right::MANAGE_CHANNELS, Right::MANAGE_INVITES];

fn shown(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

/// The dialogs, by the entry of a channel's or a category's menu, and what
/// each draws.
const DIALOGS: [(&str, &str); 4] = [
    ("Create Channel", "channel-preview"),
    ("Edit Channel", "edit-channel"),
    ("Create Category", "category-name-confirm"),
    ("Invite People", "invites"),
];

fn open_dialog(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext, at: usize) {
    let items = shell.read_with(vcx, |s, cx| {
        let mut items = s.channel_menu(ch(GAMES), cx);
        items.extend(s.category_menu(&GroupKey::Category(cat(1)), cx));
        items
    });
    let (entry, drawn) = DIALOGS[at];
    choose(vcx, &items, &[entry]);
    assert!(shown(vcx, drawn), "{entry}");
}

fn click_beside(vcx: &mut VisualTestContext) {
    vcx.simulate_click(gpui::point(px(6.), px(400.)), gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// A click beside a dialog closes it while nothing was typed in it. What was
/// typed is only thrown away on purpose.
#[gpui::test]
fn a_click_beside_a_dialog_keeps_what_was_typed(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, ALL);
    categories(&models, &mut vcx, 71, LIST);
    for (at, (entry, drawn)) in DIALOGS.into_iter().enumerate() {
        open_dialog(&shell, &mut vcx, at);
        click_beside(&mut vcx);
        assert!(!shown(&mut vcx, drawn), "{entry}: nothing typed");
        if entry == "Invite People" {
            continue;
        }
        open_dialog(&shell, &mut vcx, at);
        vcx.simulate_input("plans");
        click_beside(&mut vcx);
        assert!(shown(&mut vcx, drawn), "{entry}: typed");
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(!shown(&mut vcx, drawn), "{entry}: Escape");
    }
}

/// A dialog closes when the user may not make its change any more.
#[gpui::test]
fn a_dialog_goes_with_the_right_it_is_for(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    for (at, (entry, drawn)) in (0..).zip(DIALOGS) {
        let rev = 70 + 10 * at as u64;
        hold(&models, &mut vcx, rev, ALL);
        categories(&models, &mut vcx, rev + 1, LIST);
        open_dialog(&shell, &mut vcx, at);
        let still = ALL[usize::from(entry == "Invite People")];
        hold(&models, &mut vcx, rev + 2, &[still]);
        assert!(shown(&mut vcx, drawn), "{entry}: another right went");
        hold(&models, &mut vcx, rev + 3, &[]);
        assert!(!shown(&mut vcx, drawn), "{entry}");
    }
    let made = |op: &ChannelOp| matches!(op, ChannelOp::CreateChannel(_));
    assert!(!sent.managed.borrow().iter().any(made));
}

/// A room's status that is too long is not sent short: the line under it
/// says so and Enter waits.
#[gpui::test]
fn a_status_that_is_too_long_is_not_cut(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), Duration::from_secs(5), cx);
    });
    vcx.run_until_parked();
    click(&mut vcx, "voice-room-status-10");
    assert!(shown(&mut vcx, "voice-room-editor"));
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input(&"a".repeat(129));
    assert!(shown(&mut vcx, "voice-room-status-long"));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(shown(&mut vcx, "voice-room-editor"), "nothing was sent");
    vcx.simulate_keystrokes("backspace");
    vcx.run_until_parked();
    assert!(!shown(&mut vcx, "voice-room-status-long"));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(!shown(&mut vcx, "voice-room-editor"));
}
