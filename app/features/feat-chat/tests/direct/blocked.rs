//! A DM with someone the viewer blocked, or who blocked them (UI-85).

use std::sync::Arc;

use gpui::{TestAppContext, px, size};
use owncord_client::types::{
    ClientMessageId, DeltaKind, DmRow, FailReason, MessageKey, MessageRow, Rev, RowState, UserId,
    WindowKey, WsErrorCode,
};
use owncord_viewmodel::fixtures;

use super::chats::apply;
use super::{DM, Rig, ch, open, open_rows};

const ANN: i64 = 2;

fn block(users: &[i64]) -> DeltaKind {
    DeltaKind::BlocksChanged {
        users: users.iter().map(|u| UserId::new(*u).unwrap()).collect(),
    }
}

fn placeholder(r: &mut Rig) -> String {
    r.shell.read_with(&r.vcx, |s, cx| {
        s.dock().read(cx).composer().placeholder(cx).to_string()
    })
}

#[gpui::test]
fn the_box_of_a_blocked_person_is_locked(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let free = placeholder(&mut r);
    apply(&mut r, 2, vec![block(&[ANN])]);
    assert_eq!(
        placeholder(&mut r),
        "You've blocked this user. Unblock to send messages."
    );
    r.vcx.simulate_input("hi");
    r.vcx.simulate_keystrokes("enter");
    assert!(r.sent.0.borrow().is_empty());
    apply(&mut r, 3, vec![block(&[])]);
    assert_eq!(placeholder(&mut r), free);
}

/// The server refuses a DM without a reason: the box says so until the
/// other person writes, or the refused message is gone.
#[gpui::test]
fn a_refused_dm_locks_the_box_until_they_write(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let free = placeholder(&mut r);
    let window = WindowKey(ch(DM));
    let base = (*fixtures::messages(DM, 1)[0]).clone();
    let key = MessageKey::Local(ClientMessageId::new(1_800_000_000_000, [7; 16]).unwrap());
    let mine = |state| {
        Arc::new(MessageRow {
            key,
            state,
            ..base.clone()
        })
    };
    let refused = RowState::Failed(FailReason::Refused(Some(WsErrorCode::Forbidden)));
    let append = |row| DeltaKind::MessagesAppended {
        window,
        rows: vec![row],
    };
    apply(&mut r, 2, vec![append(mine(RowState::Pending))]);
    assert_eq!(placeholder(&mut r), free);
    let row = mine(refused);
    apply(&mut r, 3, vec![DeltaKind::MessageReplaced { window, row }]);
    assert_eq!(
        placeholder(&mut r),
        "You can't message this user right now."
    );

    let mut theirs = base.clone();
    theirs.author = UserId::new(ANN).unwrap();
    apply(&mut r, 4, vec![append(Arc::new(theirs))]);
    assert_eq!(placeholder(&mut r), free);
}

/// A read of the conversation puts the unsent messages below everything the
/// server has: what they wrote since still ends the refusal.
#[gpui::test]
fn a_refused_dm_below_a_newer_message_locks_nothing(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let free = placeholder(&mut r);
    let window = WindowKey(ch(DM));
    let base = (*fixtures::messages(DM, 1)[0]).clone();
    let refused = MessageRow {
        key: MessageKey::Local(ClientMessageId::new(1_800_000_000_000, [7; 16]).unwrap()),
        state: RowState::Failed(FailReason::Refused(Some(WsErrorCode::Forbidden))),
        timestamp: "2026-12-24T10:00:00.5Z".into(),
        ..base.clone()
    };
    let mut rev = 1;
    for (theirs, locked) in [
        ("2026-12-24T10:00:00Z", true),
        ("2026-12-24T10:00:01Z", false),
    ] {
        rev += 1;
        let theirs = MessageRow {
            author: UserId::new(ANN).unwrap(),
            timestamp: theirs.into(),
            ..base.clone()
        };
        let snapshot = DeltaKind::WindowSnapshot {
            window,
            rev: Rev(rev),
            rows: Arc::from([Arc::new(theirs), Arc::new(refused.clone())]),
            stale: false,
        };
        apply(&mut r, rev, vec![snapshot]);
        assert_eq!(placeholder(&mut r) != free, locked);
    }
}

/// The list names no author, so a preview goes when everybody else in the
/// conversation is blocked, or when it arrived live from somebody who is.
#[gpui::test]
fn the_preview_of_a_blocked_person_is_not_shown(cx: &mut TestAppContext) {
    let rows = vec![
        fixtures::dm(DM, "ann", ANN, "hello"),
        fixtures::group(200, "Trip", Some(1), &[ANN, 3], "tickets"),
        fixtures::dm(DM + 1, "bo", 40, ""),
        Arc::new(DmRow {
            last_author: UserId::new(ANN),
            ..(*fixtures::group(201, "Lunch", Some(1), &[ANN, 3], "pizza")).clone()
        }),
    ];
    let mut r = open_rows(cx, size(px(1280.), px(720.)), rows);
    r.click("direct-button");
    let previews =
        |r: &Rig| (r.shell).read_with(&r.vcx, |s, cx| s.dock().read(cx).chat_previews(cx));
    let before = previews(&r);
    assert_eq!(before[..2], ["hello", "tickets"]);
    apply(&mut r, 2, vec![block(&[ANN])]);
    let after = previews(&r);
    assert_eq!(after[..2], ["Blocked message", "tickets"]);
    assert_eq!(after[2], before[2], "nothing to hide");
    assert_eq!((&*before[3], &*after[3]), ("pizza", "Blocked message"));
}
