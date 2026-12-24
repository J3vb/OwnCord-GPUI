//! Which conversations alert: the one on screen, and threads.

use std::sync::Arc;

use gpui::TestAppContext;
use owncord_client::types::{DeltaKind, HistoryEdge, LiveAlert, ThreadInfo, ThreadRow};
use owncord_viewmodel::fixtures;

use super::{FOX, GAMES, channel, rig, session};

/// The DM popup follows the same rule as the main pane.
#[gpui::test]
fn a_dm_open_in_the_popup_notifies_only_deep_in_history(cx: &mut TestAppContext) {
    const DM: i64 = 60;
    let rig = rig(cx);
    rig.look_at(true, true, cx);
    cx.update(|cx| {
        let dms = vec![fixtures::dm(DM, "fox", FOX, "")];
        fixtures::set_dms(&rig.models, session(1), dms, cx);
        rig.models.update(cx, |m, cx| {
            m.navigator.update(cx, |n, _| {
                n.open_dm_popup(channel(DM));
                n.set_dm_at_bottom(false);
            });
        });
    });
    assert!(!rig.alerts(DM, 10, cx), "scrolled up");
    rig.newer_edge(DM, HistoryEdge::More, cx);
    assert!(rig.alerts(DM, 11, cx), "after a jump");
}

/// A hint tells of a new message in a thread without its text. One in a
/// post the reader does not follow, or is not known to, stays silent.
#[gpui::test]
fn only_a_followed_threads_hint_alerts(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    let post = |id: i64, following| {
        let info: ThreadInfo = serde_json::from_value(serde_json::json!({
            "id": id, "parent_id": GAMES, "name": "post", "starter_message_id": null,
            "archived": false, "locked": false, "auto_archive_minutes": 1440,
            "message_count": 3, "created_at": "2026-12-19T10:00:00Z"
        }))
        .unwrap();
        Arc::new(ThreadRow::from_wire(&info, following))
    };
    let threads = vec![post(70, Some(false)), post(71, None), post(72, Some(true))].into();
    rig.apply(1, DeltaKind::ThreadsChanged { threads }, cx);
    for id in [70, 71, 72] {
        let hint = serde_json::from_value(serde_json::json!({
            "channel_id": id, "message_id": 40, "author_id": FOX,
            "mentions_you": false, "mentions_everyone": false
        }))
        .unwrap();
        rig.offer(1, LiveAlert::Activity(vec![hint].into()), cx);
        let expected = usize::from(id == 72);
        assert_eq!(rig.recorder.notices().len(), expected, "thread {id}");
    }
}
