//! Editing and deleting a message.

use super::*;

pub(super) fn box_text(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> String {
    vcx.read_entity(shell, |s, cx| s.composer().value(cx).to_string())
}

/// Up in the empty composer edits the viewer's last message in place;
/// Enter saves the trimmed text, and unchanged text sends nothing. Up in a
/// composer with text is the caret's (UI-28).
#[gpui::test]
fn up_in_the_empty_composer_edits_the_last_own_message(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let editing = |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, _| s.editing());
    let original = fixtures::messages(fixtures::GENERAL, 12)[11]
        .content
        .to_string();

    vcx.simulate_keystrokes("up");
    assert_eq!(editing(&mut vcx), Some(row_id(11)));
    assert!(vcx.debug_bounds("edit-field").is_some());
    vcx.simulate_keystrokes("enter");
    assert_eq!(editing(&mut vcx), None, "Enter closes the field");
    assert!(
        sent.actions.borrow().is_empty(),
        "unchanged text sends nothing"
    );

    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" again  ");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        *sent.actions.borrow(),
        [(
            ch(fixtures::GENERAL),
            row_id(11),
            MessageAction::Edit {
                content: format!("{original} again"),
            },
        )]
    );
    assert!(vcx.debug_bounds("edit-field").is_none());
    assert_eq!(
        composer_text(&shell, &mut vcx),
        "",
        "the composer kept nothing"
    );

    vcx.simulate_input("x");
    vcx.simulate_keystrokes("up");
    assert_eq!(editing(&mut vcx), None, "Up with text moves the caret");
}

/// An edit the server refuses opens again with the text and says so; when
/// the channel was left meanwhile nothing opens there.
#[gpui::test]
fn a_refused_edit_opens_again_with_its_text(cx: &mut TestAppContext) {
    use owncord_client::types::ActionOutcome;
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    sent.thread_outcome.set(Some(ActionOutcome::Refused(None)));
    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" again");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let text = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| {
            s.edit_field().map(|f| f.value(cx).to_string())
        })
    };
    assert!(text(&mut vcx).unwrap().ends_with(" again"));
    assert!(vcx.debug_bounds("edit-error").is_some());
    vcx.simulate_input("!");
    vcx.run_until_parked();
    assert!(text(&mut vcx).unwrap().ends_with(" again!"));
    assert!(vcx.debug_bounds("edit-error").is_none(), "typing clears it");

    // Saved and left before the answer is read.
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.save_edit(window, cx);
            s.select_channel(ch(2), cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(text(&mut vcx), None);
    assert_eq!(toast_texts(&mut vcx), ["Couldn't edit the message"]);

    // Saved, then another edit begun and closed before the answer is read.
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.select_channel(ch(fixtures::GENERAL), cx));
        window.refresh();
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("up");
    vcx.run_until_parked();
    assert!(text(&mut vcx).unwrap().ends_with(" again!"), "kept");
    vcx.simulate_input(" once more");
    let row = fixtures::messages(fixtures::GENERAL, 12)[11].clone();
    let sends = sent.actions.borrow().len();
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.save_edit(window, cx);
            s.start_edit(&row, window, cx);
            s.cancel_edit(window, cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(sent.actions.borrow().len(), sends + 1);
    assert_eq!(text(&mut vcx), None, "the newer edit ends the older one");
}

/// The edit field shows a mention by its name, and saving stores the id
/// again; saving it untouched sends nothing.
#[gpui::test]
fn the_edit_field_shows_names_and_saves_ids(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let (id, name) = vcx.read_entity(&models, |m, cx| {
        let member = &m.shown_members().read(cx).members()[1];
        (member.user, member.name.to_string())
    });
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
    row.content = Arc::from(format!("hi <@{id}>"));
    let row = Arc::new(row);
    let edit = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_edit(&row, window, cx)));
        vcx.run_until_parked();
    };
    edit(&mut vcx);
    let shown = vcx.read_entity(&shell, |s, cx| {
        s.edit_field().unwrap().value(cx).to_string()
    });
    assert_eq!(shown, format!("hi @{name}"));
    vcx.simulate_keystrokes("enter");
    assert!(sent.actions.borrow().is_empty());
    edit(&mut vcx);
    vcx.simulate_input(" yo");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.actions.borrow().last().unwrap().2,
        MessageAction::Edit {
            content: format!("hi <@{id}> yo")
        }
    );
}

/// Up edits the last own message even when newer messages from others
/// pushed it above the fold: the list scrolls the field into view.
#[gpui::test]
fn up_reveals_a_last_own_message_above_the_fold(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let texts: Vec<String> = (0..52).map(|n| format!("line {n}")).collect();
    let others: Vec<_> = fixtures::messages_with(fixtures::GENERAL, &texts)[12..]
        .iter()
        .map(|r| {
            let mut r = (**r).clone();
            r.author = fixtures::messages(fixtures::GENERAL, 12)[9].author;
            Arc::new(r)
        })
        .collect();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: others,
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("message-row-11").is_none(),
        "the own message is above the fold"
    );
    vcx.simulate_keystrokes("up");
    assert_eq!(
        vcx.read_entity(&shell, |s, _| s.editing()),
        Some(row_id(11))
    );
    assert!(
        vcx.debug_bounds("edit-field").is_some(),
        "scrolled into view"
    );
}

/// Escape and the cancel link close the edit without saving and give the
/// composer the focus back; saving blank text asks to delete instead.
#[gpui::test]
fn escape_cancels_an_edit_and_blank_text_asks_to_delete(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let editing = |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, _| s.editing());
    hover(&mut vcx, "message-row-9");
    assert!(
        vcx.debug_bounds("hover-edit-9").is_none(),
        "not the viewer's"
    );
    hover(&mut vcx, "message-row-11");
    click(&mut vcx, "hover-edit-11");
    assert_eq!(editing(&mut vcx), Some(row_id(11)));
    vcx.simulate_keystrokes("escape");
    assert_eq!(editing(&mut vcx), None);
    let focused = vcx.update(|window, cx| shell.read(cx).composer().is_focused(window, cx));
    assert!(focused, "the composer has the focus back");

    // An Escape that ends an input method's composition keeps the edit,
    // and in the composer it keeps a reply.
    hover(&mut vcx, "message-row-11");
    click(&mut vcx, "hover-edit-11");
    let field = vcx.read_entity(&shell, |s, _| s.edit_field().cloned().unwrap());
    vcx.update(|window, cx| field.simulate_preedit("ka", 2, window, cx));
    vcx.simulate_keystrokes("escape");
    assert_eq!(editing(&mut vcx), Some(row_id(11)), "the composition only");
    click(&mut vcx, "edit-cancel");
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    preedit(&shell, &mut vcx, "ka", 2);
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("reply-bar").is_some(), "the reply stays");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("reply-bar").is_none());
    vcx.update(|window, cx| {
        let composer = shell.read(cx).composer().clone();
        composer.set_value("", window, cx);
    });

    hover(&mut vcx, "message-row-11");
    click(&mut vcx, "hover-edit-11");
    click(&mut vcx, "edit-cancel");
    assert_eq!(editing(&mut vcx), None, "the cancel link");

    hover(&mut vcx, "message-row-11");
    click(&mut vcx, "hover-edit-11");
    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.simulate_keystrokes("enter");
    assert_eq!(editing(&mut vcx), None);
    assert!(
        sent.actions.borrow().is_empty(),
        "nothing before the confirm"
    );
    click(&mut vcx, "delete-message-confirm");
    assert_eq!(
        *sent.actions.borrow(),
        [(ch(fixtures::GENERAL), row_id(11), MessageAction::Delete)]
    );
}

fn edit_text(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<String> {
    vcx.read_entity(shell, |s, cx| {
        s.edit_field().map(|f| f.value(cx).to_string())
    })
}

#[gpui::test]
fn an_edit_scrolled_out_of_view_keeps_its_typing(cx: &mut TestAppContext) {
    use owncord_client::types::DeltaKind;
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("up");
    let texts: Vec<String> = (0..52).map(|n| format!("line {n}")).collect();
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts)[12..].to_vec();
    let window = WindowKey(ch(fixtures::GENERAL));
    apply(
        &models,
        &mut vcx,
        2,
        DeltaKind::MessagesAppended { window, rows },
    );
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    vcx.simulate_input("still here");
    vcx.run_until_parked();
    assert!(edit_text(&shell, &mut vcx).unwrap().ends_with("still here"));
    assert_eq!(box_text(&shell, &mut vcx), "");
}

#[gpui::test]
fn deleting_the_edited_message_closes_the_edit(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, MessageKey};
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("up");
    let window = WindowKey(ch(fixtures::GENERAL));
    let key = MessageKey::Server(row_id(11));
    apply(
        &models,
        &mut vcx,
        2,
        DeltaKind::MessageRemoved { window, key },
    );
    assert_eq!(edit_text(&shell, &mut vcx), None);
    assert!(
        toast_texts(&mut vcx)
            .iter()
            .any(|t| t == "The message you were editing was deleted.")
    );
    vcx.simulate_input("x");
    assert_eq!(box_text(&shell, &mut vcx), "x");
}

#[gpui::test]
fn a_changed_edit_left_behind_comes_back(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" draft");
    for channel in [2, fixtures::GENERAL] {
        vcx.update(|window, cx| {
            shell.update(cx, |s, cx| s.select_channel(ch(channel), cx));
            window.refresh();
        });
        vcx.run_until_parked();
    }
    assert_eq!(edit_text(&shell, &mut vcx), None);
    vcx.simulate_keystrokes("up");
    assert!(edit_text(&shell, &mut vcx).unwrap().ends_with(" draft"));

    vcx.simulate_keystrokes("escape up");
    assert!(!edit_text(&shell, &mut vcx).unwrap().ends_with(" draft"));
}

#[gpui::test]
fn an_unconfirmed_edit_opens_again_with_its_text(cx: &mut TestAppContext) {
    use owncord_client::types::ActionOutcome;
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    sent.thread_outcome.set(Some(ActionOutcome::Unconfirmed));
    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" again");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(edit_text(&shell, &mut vcx).unwrap().ends_with(" again"));
    assert!(vcx.debug_bounds("edit-error").is_some());
}

#[gpui::test]
fn emptying_a_caption_keeps_the_picture(cx: &mut TestAppContext) {
    use owncord_client::types::DeltaKind;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
    row.attachments = Arc::from(vec![picture("a1")]);
    let row = Arc::new(row);
    let window = WindowKey(ch(fixtures::GENERAL));
    apply(
        &models,
        &mut vcx,
        2,
        DeltaKind::MessageReplaced {
            window,
            row: Arc::clone(&row),
        },
    );
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_edit(&row, window, cx)));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.edit_field().unwrap().set_value("", window, cx);
            s.save_edit(window, cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(
        sent.actions.borrow().last().unwrap().2,
        MessageAction::Edit {
            content: String::new()
        }
    );
}

/// A message stored with space around it, saved untouched, is no edit.
#[gpui::test]
fn saving_an_untouched_message_sends_nothing(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
    row.content = Arc::from(" as it was \n");
    let row = Arc::new(row);
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_edit(&row, window, cx)));
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    assert_eq!(vcx.read_entity(&shell, |s, _| s.editing()), None);
    assert!(sent.actions.borrow().is_empty());
}
