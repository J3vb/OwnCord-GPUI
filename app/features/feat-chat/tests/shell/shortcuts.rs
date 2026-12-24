//! The shortcuts between channels, for the whole server, the emoji picker
//! and files (D-491).

use super::*;

fn unread(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rows: &[(i64, u32, u32)]) {
    vcx.update(|_, cx| {
        for &(channel, unread, mentions) in rows {
            fixtures::set_unread(models, session(), channel, unread, mentions, cx);
        }
    });
    vcx.run_until_parked();
}

fn keys_open(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext, keys: &str) -> i64 {
    vcx.simulate_keystrokes(keys);
    open_channel(shell, vcx).unwrap().get()
}

/// Alt+Shift+Down and Up go to the next channel with news, also inside a
/// folded category. A muted channel counts only with a mention.
#[gpui::test]
fn the_unread_step_skips_quiet_and_muted_channels(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let (down, up) = ("alt-shift-down", "alt-shift-up");
    assert_eq!(keys_open(&shell, &mut vcx, down), 1, "nothing is unread");

    unread(&models, &mut vcx, &[(2, 3, 0), (4, 1, 0)]);
    models.update(&mut vcx, |m, cx| {
        let key = m.server_key(session(), cx).cloned().unwrap();
        let levels = m.notify_levels.clone();
        levels.update(cx, |l, cx| l.mute(&key, ch(2), None, cx));
    });
    let at = bounds(&mut vcx, "category-cat:1").center();
    vcx.simulate_click(at, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(
        keys_open(&shell, &mut vcx, down),
        4,
        "2 is muted, 3 is read"
    );

    unread(&models, &mut vcx, &[(2, 4, 1), (4, 0, 0)]);
    assert_eq!(keys_open(&shell, &mut vcx, up), 2, "a mention counts");
    unread(&models, &mut vcx, &[(2, 0, 0)]);
    assert_eq!(keys_open(&shell, &mut vcx, down), 2, "all is read");
}

/// In a direct message the keys move through the direct messages.
#[gpui::test]
fn a_direct_message_steps_through_direct_messages(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        let dms = [(100, "ann", 2), (101, "ben", 3), (102, "cas", 4)];
        let dms = dms.map(|(id, name, user)| fixtures::dm(id, name, user, "hello"));
        fixtures::set_dms(&models, session(), dms.to_vec(), cx);
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_channel(session(), ch(100));
            cx.notify();
        });
    });
    unread(&models, &mut vcx, &[(2, 1, 0), (102, 1, 0)]);
    let next = keys_open(&shell, &mut vcx, "alt-down");
    assert!(next > 100, "not a channel: {next}");
    assert_eq!(keys_open(&shell, &mut vcx, "alt-up"), 100);
    assert_eq!(keys_open(&shell, &mut vcx, "alt-shift-down"), 102);
}

/// Shift+Escape reads the whole server.
#[gpui::test]
fn shift_escape_reads_the_server(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("shift-escape");
    assert_eq!(
        *sent.server_calls.borrow(),
        [format!("read {}", session().get())]
    );
}

/// Edge case: the search field or an open dialog keeps the keys, so
/// Shift+Escape there does not read the server behind it.
#[gpui::test]
fn the_search_field_and_a_dialog_keep_the_keys(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    unread(&models, &mut vcx, &[(3, 1, 0)]);
    vcx.simulate_keystrokes("ctrl-f shift-escape");
    assert!(sent.server_calls.borrow().is_empty(), "the search field");
    vcx.simulate_keystrokes("ctrl-e ctrl-g");
    assert!(!shell.read_with(&vcx, |s, _| s.reaction_picker().is_some()));
    assert_eq!(keys_open(&shell, &mut vcx, "alt-shift-down"), 1);
    vcx.simulate_input("map");
    assert_eq!(composer_text(&shell, &mut vcx), "", "still the search");
    vcx.simulate_keystrokes("escape escape");

    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        let me = owncord_client::types::UserId::new(1).unwrap();
        servers.update(cx, |s, _| s.set_user(session(), me));
    });
    click(&mut vcx, "user-identity");
    click(&mut vcx, "log-out");
    bounds(&mut vcx, "log-out-confirm");
    assert_eq!(keys_open(&shell, &mut vcx, "alt-shift-down"), 1);
    vcx.simulate_keystrokes("shift-escape ctrl-e ctrl-shift-u");
    assert!(sent.server_calls.borrow().is_empty(), "a dialog");
    assert!(!shell.read_with(&vcx, |s, _| s.reaction_picker().is_some()));
    assert!(!vcx.did_prompt_for_paths());
}

/// Ctrl+E opens the emoji picker for the message box, puts the pick there,
/// and closes it when pressed again.
#[gpui::test]
fn ctrl_e_opens_and_closes_the_emoji_picker(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let shown =
        |vcx: &VisualTestContext| shell.read_with(vcx, |s, _| s.reaction_picker().is_some());
    vcx.simulate_input("hi ");
    vcx.simulate_keystrokes("ctrl-e");
    vcx.run_until_parked();
    assert!(shown(&vcx));
    vcx.simulate_keystrokes("ctrl-e");
    vcx.run_until_parked();
    assert!(!shown(&vcx));
    vcx.simulate_keystrokes("ctrl-e");
    vcx.run_until_parked();
    click(&mut vcx, "emoji-0");
    vcx.simulate_input("x");
    let text = composer_text(&shell, &mut vcx);
    assert!(text.starts_with("hi ") && text.ends_with('x') && text.len() > 5);
}
