//! What outlives a closed window.

use super::*;

/// Close to tray drops the window and keeps the app: the closed window's
/// shell goes with it, so the next window's list hears of new messages.
#[gpui::test]
fn a_closed_windows_shell_is_let_go(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, Rev};

    let size = size(px(1280.), px(720.));
    let (shell, _, mut vcx, models) = open_with_models(cx, size);
    assert!(vcx.debug_bounds("message-row-11").is_some());
    let closed = shell.downgrade();
    let (panel, dock, tray) = vcx.update(|_, cx| {
        let s = shell.read(cx);
        (
            s.thread_panel().downgrade(),
            s.dock().downgrade(),
            s.tray().downgrade(),
        )
    });
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();
    assert!(closed.upgrade().is_none(), "the closed shell is still held");
    assert!(panel.upgrade().is_none());
    assert!(dock.upgrade().is_none());
    assert!(tray.upgrade().is_none());

    let m = models.clone();
    let chat = Chat(Rc::new(Sent::default()));
    let (_shell, _, mut vcx) = owncord_ui::testing::open_window(cx, size, move |w, cx| {
        cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx))
    });
    vcx.run_until_parked();
    let rows = fixtures::messages_with(fixtures::GENERAL, &["hello"; 13]);
    apply(
        &models,
        &mut vcx,
        Rev(2).0,
        DeltaKind::MessagesAppended {
            window: WindowKey(ch(fixtures::GENERAL)),
            rows: vec![Arc::clone(&rows[12])],
        },
    );
    assert!(
        vcx.debug_bounds("message-row-12").is_some(),
        "the new row is not shown"
    );
}

/// Close to tray while a dialog of the sidebar stands open: the dialog goes
/// with its window.
#[gpui::test]
fn an_open_dialog_is_let_go_with_its_window(cx: &mut TestAppContext) {
    use super::server_buttons::hold;
    use owncord_viewmodel::Right;

    for dialog in ["edit-channel", "invites"] {
        let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
        let rights = [Right::MANAGE_CHANNELS, Right::MANAGE_INVITES];
        hold(&models, &mut vcx, 70, &rights);
        let items = shell.read_with(&vcx, |s, cx| s.channel_menu(ch(fixtures::GENERAL), cx));
        let item = match dialog {
            "invites" => "Invite People",
            _ => "Edit Channel",
        };
        choose(&mut vcx, &items, &[item]);
        assert!(vcx.debug_bounds(dialog).is_some(), "{dialog}");
        let overlay = shell.read_with(&vcx, |s, _| s.overlay_host().downgrade());
        drop((shell, items));
        vcx.update(|w, _| w.remove_window());
        vcx.run_until_parked();
        assert!(overlay.upgrade().is_none(), "{dialog} is still held");
    }
}

/// A new window on the same models, as after a trip to the tray.
pub(super) fn reopen(
    cx: &mut TestAppContext,
    models: &Entity<ViewModels>,
    size: Size<Pixels>,
) -> (Entity<ServerShell>, VisualTestContext) {
    reopen_with(cx, models, size, &Rc::new(Sent::default()))
}

/// [`reopen`], which asks `sent`.
pub(super) fn reopen_with(
    cx: &mut TestAppContext,
    models: &Entity<ViewModels>,
    size: Size<Pixels>,
    sent: &Rc<Sent>,
) -> (Entity<ServerShell>, VisualTestContext) {
    let (m, chat) = (models.clone(), Chat(Rc::clone(sent)));
    let (shell, _, vcx) = owncord_ui::testing::open_window(cx, size, move |w, cx| {
        cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx))
    });
    vcx.run_until_parked();
    (shell, vcx)
}

/// Close to tray drops the window: what was half typed is there again in
/// the next one.
#[gpui::test]
fn half_typed_text_outlives_a_closed_window(cx: &mut TestAppContext) {
    let size = size(px(1280.), px(720.));
    let (shell, _, mut vcx, models) = open_with_models(cx, size);
    vcx.simulate_input("half a message");
    vcx.run_until_parked();
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();

    let (shell, mut vcx) = reopen(cx, &models, size);
    assert_eq!(composer_text(&shell, &mut vcx), "half a message");
}

#[gpui::test]
fn a_half_typed_edit_outlives_a_closed_window(cx: &mut TestAppContext) {
    let size = size(px(1280.), px(720.));
    let (shell, _, mut vcx, models) = open_with_models(cx, size);
    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" again");
    vcx.run_until_parked();
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();

    let (shell, mut vcx) = reopen(cx, &models, size);
    vcx.simulate_keystrokes("up");
    vcx.run_until_parked();
    let text = vcx.read_entity(&shell, |s, cx| {
        s.edit_field().map(|f| f.value(cx).to_string())
    });
    assert!(text.unwrap().ends_with(" again"));
}

/// The same for an edit that was sent, when the server refuses it with no
/// window left to show it in.
#[gpui::test]
fn a_refused_edit_outlives_a_closed_window(cx: &mut TestAppContext) {
    let size = size(px(1280.), px(720.));
    let (shell, sent, mut vcx, models) = open_with_models(cx, size);
    sent.thread_outcome
        .set(Some(owncord_client::types::ActionOutcome::Refused(None)));
    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" again");
    vcx.update(|w, cx| {
        shell.update(cx, |s, cx| s.save_edit(w, cx));
        w.remove_window();
    });
    drop(shell);
    vcx.run_until_parked();

    let (shell, mut vcx) = reopen(cx, &models, size);
    assert_eq!(toast_texts(&mut vcx), ["Couldn't edit the message"]);
    vcx.simulate_keystrokes("up");
    vcx.run_until_parked();
    let text = vcx.read_entity(&shell, |s, cx| {
        s.edit_field().map(|f| f.value(cx).to_string())
    });
    assert!(text.unwrap().ends_with(" again"));
}

/// The thread's first message acts on a click as the rows do.
#[gpui::test]
fn a_link_in_the_thread_starter_opens(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, Rev};

    let (_shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    let url = "https://example.com/vote";
    let mut starter =
        (*fixtures::messages_with(fixtures::GENERAL, &["a", "b", "c", url])[3]).clone();
    starter.thread = Some(ch(50));
    apply(
        &models,
        &mut vcx,
        Rev(3).0,
        DeltaKind::MessageReplaced {
            window: WindowKey(ch(fixtures::GENERAL)),
            row: Arc::new(starter),
        },
    );
    click(&mut vcx, "thread-chip-3");
    let b = bounds(&mut vcx, "thread-starter-text");
    let link = gpui::point(b.left() + px(20.), b.top() + px(10.));
    vcx.simulate_click(link, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(vcx.opened_url().as_deref(), Some(url));
}

#[gpui::test]
fn half_typed_text_in_a_thread_outlives_a_closed_window(cx: &mut TestAppContext) {
    let size = size(px(1280.), px(720.));
    let (shell, _, mut vcx, models) = open_with_models(cx, size);
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    click(&mut vcx, "thread-title");
    vcx.simulate_input("half a reply");
    vcx.run_until_parked();
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();

    let (shell, mut vcx) = reopen(cx, &models, size);
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    let typed = vcx.read_entity(&shell, |s, cx| {
        let panel = s.thread_panel().read(cx);
        panel.composer().value(cx).to_string()
    });
    assert_eq!(typed, "half a reply");
}
