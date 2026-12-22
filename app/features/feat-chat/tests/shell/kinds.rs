//! The buttons of the rows the server writes from a kind: Join on a live
//! call, Wave on a new member.

use std::sync::Arc;

use owncord_client::types::{
    CallRow, ChatMessageKind, DeltaGroup, DeltaKind, GroupEvent, MessageRow, Rev,
};

use super::*;

fn apply(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, kinds: Vec<DeltaKind>) {
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(9), kinds), cx);
        });
    });
    vcx.run_until_parked();
}

fn rows(rows: Vec<Arc<MessageRow>>) -> DeltaKind {
    DeltaKind::WindowSnapshot {
        window: WindowKey(ch(fixtures::GENERAL)),
        rev: Rev(9),
        rows: rows.into(),
        stale: false,
    }
}

/// `general` with posting allowed or not.
fn tree(can_send: bool) -> DeltaKind {
    DeltaKind::ChannelTreeChanged {
        channels: fixtures::channels()
            .iter()
            .map(|c| {
                let mut c = (**c).clone();
                c.can_send = Some(can_send);
                Arc::new(c)
            })
            .collect(),
    }
}

fn kind(message: i64, author: i64, kind: ChatMessageKind) -> Arc<MessageRow> {
    fixtures::group_row(
        fixtures::GENERAL,
        message,
        author,
        kind,
        GroupEvent::default(),
    )
}

/// One wave per row, sent as a reply to it; no button on the viewer's own
/// row, nor where the viewer cannot post.
#[gpui::test]
fn a_new_member_is_waved_at_once(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let join = |id, author| kind(id, author, ChatMessageKind::MemberJoin);
    apply(
        &models,
        &mut vcx,
        vec![tree(true), rows(vec![join(41, 2), join(42, 1)])],
    );
    assert!(vcx.debug_bounds("welcome-wave-1").is_none(), "own row");
    click(&mut vcx, "welcome-wave-0");
    click(&mut vcx, "welcome-wave-0");
    let to = ReplyTo {
        id: MessageId::new(41).unwrap(),
        ping: true,
    };
    assert_eq!(
        sent.9.borrow().as_slice(),
        [(ch(fixtures::GENERAL), "\u{1F44B}".to_owned(), to)]
    );

    apply(&models, &mut vcx, vec![tree(false)]);
    assert!(vcx.debug_bounds("welcome-wave-0").is_none(), "read-only");
}

/// Join shows on a live call only, and joins the call of that channel.
#[gpui::test]
fn a_live_call_is_joined_from_its_row(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let call = |id: i64, ended: Option<&str>| {
        let mut row = (*kind(id, 2, ChatMessageKind::Call)).clone();
        row.call = Some(Arc::new(CallRow {
            started_at: Arc::from("2026-12-22T10:00:00Z"),
            ended_at: ended.map(Arc::from),
            participants: Arc::default(),
        }));
        Arc::new(row)
    };
    let ended = call(41, Some("2026-12-22T10:05:00Z"));
    apply(&models, &mut vcx, vec![rows(vec![ended, call(42, None)])]);
    assert!(vcx.debug_bounds("call-join-0").is_none());
    click(&mut vcx, "call-join-1");
    assert_eq!(
        sent.5.borrow().as_slice(),
        [VoiceAsk::Join(session(), ch(fixtures::GENERAL))]
    );
}
