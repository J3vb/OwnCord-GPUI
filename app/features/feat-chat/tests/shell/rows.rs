//! Rows that stand out: authors who are no members.

use std::sync::Arc;

use owncord_client::types::{Byline, DeltaGroup, DeltaKind, MessageRow, Rev, UserId};

use super::*;

/// Shows `general` with one row per text, each changed by `edit`.
fn show(
    cx: &mut TestAppContext,
    texts: &[&str],
    edit: impl Fn(usize, &mut MessageRow),
) -> VisualTestContext {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let rows: Vec<Arc<MessageRow>> = fixtures::messages_with(fixtures::GENERAL, texts)
        .iter()
        .enumerate()
        .map(|(ix, r)| {
            let mut row = MessageRow::clone(r);
            row.author = UserId::new(2).unwrap();
            edit(ix, &mut row);
            Arc::new(row)
        })
        .collect();
    let snapshot = DeltaKind::WindowSnapshot {
        window: WindowKey(ch(1)),
        rev: Rev(9),
        rows: rows.into(),
        stale: false,
    };
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(9), vec![snapshot]), cx);
        });
    });
    vcx.run_until_parked();
    vcx
}

fn height(vcx: &mut VisualTestContext, row: &'static str) -> gpui::Pixels {
    bounds(vcx, row).size.height
}

/// A webhook post and an imported message carry a label, and two webhook
/// names on one account never share a head.
#[gpui::test]
fn authors_who_are_no_members_are_labelled_and_kept_apart(cx: &mut TestAppContext) {
    let mut vcx = show(cx, &["one", "two", "three"], |ix, row| {
        row.author_name = Arc::from(["Builds", "Builds", "Alerts"][ix]);
        row.byline = Byline::Webhook { avatar_id: None };
    });
    assert!(vcx.debug_bounds("author-tag").is_some());
    let same = height(&mut vcx, "message-row-1");
    assert!(height(&mut vcx, "message-row-0") > same);
    assert!(height(&mut vcx, "message-row-2") > same);

    let mut plain = show(cx, &["one"], |_, _| {});
    assert!(plain.debug_bounds("author-tag").is_none());
}
