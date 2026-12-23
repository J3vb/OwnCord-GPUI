//! Messages of blocked people in the chat (UI-85).

use owncord_client::types::{DeltaGroup, DeltaKind, JumpLanding, Rev, UserId};

use super::*;

fn apply(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, kind: DeltaKind) {
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(2), vec![kind]), cx);
        });
    });
    vcx.run_until_parked();
}

fn block(users: &[i64]) -> DeltaKind {
    DeltaKind::BlocksChanged {
        users: users.iter().map(|u| UserId::new(*u).unwrap()).collect(),
    }
}

/// The sample's rows 8 and 9 are user 5's.
const THEM: i64 = 5;

#[gpui::test]
fn blocked_messages_fold_and_show_again(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(vcx.debug_bounds("message-row-8").is_some());
    apply(&models, &mut vcx, block(&[THEM]));
    let line = bounds(&mut vcx, "blocked-run-8");
    assert!(vcx.debug_bounds("message-row-8").is_none());
    assert!(vcx.debug_bounds("message-row-9").is_none());
    let after = bounds(&mut vcx, "message-row-10");
    assert_eq!(after.origin.y, line.bottom(), "no gap and no overlap");

    click(&mut vcx, "blocked-toggle-8");
    let (line, first) = (
        bounds(&mut vcx, "blocked-run-8"),
        bounds(&mut vcx, "message-row-8"),
    );
    assert!(line.bottom() <= first.origin.y, "the line stays above");
    assert!(vcx.debug_bounds("message-row-9").is_some());

    click(&mut vcx, "blocked-toggle-8");
    assert!(vcx.debug_bounds("message-row-9").is_none());

    apply(&models, &mut vcx, block(&[]));
    assert!(vcx.debug_bounds("blocked-run-8").is_none());
    assert!(vcx.debug_bounds("message-row-9").is_some());
}

/// A jump into a folded run opens it, so the message it is about is seen.
#[gpui::test]
fn a_jump_to_a_blocked_message_shows_it(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    apply(&models, &mut vcx, block(&[THEM]));
    let jump = DeltaKind::JumpTarget {
        window: WindowKey(ch(fixtures::GENERAL)),
        message: row_id(9),
        landing: JumpLanding::Found,
    };
    apply(&models, &mut vcx, jump);
    assert!(vcx.debug_bounds("message-row-9").is_some());
    assert!(vcx.debug_bounds("jump-flash").is_some());
}
