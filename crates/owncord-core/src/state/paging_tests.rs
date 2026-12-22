//! History paging (section 4.8): older and newer pages, the 2,000-row cap,
//! detaching from the live tail and reattaching, and races with live
//! events and revalidation.

use super::*;
use owncord_proto::payloads::ChatDeleted;

const CH: i64 = 5;

fn w() -> WindowKey {
    WindowKey(ChannelId::new(CH).unwrap())
}

fn wire(id: i64) -> ChatMessage {
    serde_json::from_value(serde_json::json!({
        "id": id, "channel_id": CH,
        "user": {"id": 2, "username": "u2"},
        "content": format!("m{id}"), "timestamp": "2026-12-16T00:00:00Z"
    }))
    .unwrap()
}

/// A page as the server sends it: `ids` in the order given.
fn page(ids: impl IntoIterator<Item = i64>, has_more: bool) -> MessagePage {
    MessagePage {
        messages: ids.into_iter().map(wire).collect(),
        has_more,
    }
}

fn ids(s: &DomainState) -> Vec<i64> {
    s.window(w())
        .unwrap()
        .rows()
        .filter_map(|r| r.server_id().map(MessageId::get))
        .collect()
}

fn edges(s: &DomainState) -> (HistoryEdge, HistoryEdge) {
    let win = s.window(w()).unwrap();
    (win.older, win.newer)
}

/// A window opened and revalidated with the newest `n` of `total` ids.
fn opened(total: i64, n: i64) -> DomainState {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(1).unwrap(),
        name: Arc::from("me"),
    });
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    let p = page((total - n + 1..=total).rev(), total > n);
    s.finish_fetch(t, &[p], true, true, Rev(1));
    s
}

/// Serves an older page the way the fake server does: up to 100 ids
/// below `from`, newest first.
fn older_page(from: MessageId, floor: i64) -> MessagePage {
    let top = from.get() - 1;
    let bottom = (top - 99).max(floor);
    page((bottom..=top).rev(), bottom > floor)
}

fn newer_page(from: MessageId, total: i64) -> MessagePage {
    let bottom = from.get() + 1;
    let top = (bottom + 99).min(total);
    page(bottom..=top, top < total)
}

#[test]
fn older_pages_prepend_in_order_until_the_first_message() {
    let mut s = opened(250, 100);
    assert_eq!(edges(&s), (HistoryEdge::More, HistoryEdge::End));
    let (t, d) = s.begin_page(w(), PageDir::Older).unwrap();
    assert_eq!(
        d,
        vec![DeltaKind::HistoryChanged {
            window: w(),
            older: HistoryEdge::Loading,
            newer: HistoryEdge::End
        }]
    );
    assert!(
        s.begin_page(w(), PageDir::Older).is_none(),
        "one page at a time"
    );
    let out = s.finish_page(t, Ok(&older_page(t.from, 1)));
    let DeltaKind::MessagesPrepended { rows, .. } = &out.deltas[0] else {
        panic!("{:?}", out.deltas)
    };
    let got: Vec<i64> = rows
        .iter()
        .filter_map(|r| r.server_id())
        .map(MessageId::get)
        .collect();
    assert_eq!(got, (51..=150).collect::<Vec<_>>(), "oldest first");
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    s.finish_page(t, Ok(&older_page(t.from, 1)));
    assert_eq!(ids(&s), (1..=250).collect::<Vec<_>>());
    assert_eq!(edges(&s), (HistoryEdge::End, HistoryEdge::End));
    assert!(s.begin_page(w(), PageDir::Older).is_none());
}

/// Scrolling deep into history detaches the window; live messages are held
/// (no hole); paging back down reattaches and merges them in order.
#[test]
fn deep_history_detaches_holds_live_rows_and_reattaches() {
    let total = 3_000;
    let mut s = opened(total, 100);
    while s.window(w()).unwrap().rows().count() < HISTORY_ROWS {
        let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
        s.finish_page(t, Ok(&older_page(t.from, 1)));
    }
    assert!(!s.is_detached(w()));
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    let out = s.finish_page(t, Ok(&older_page(t.from, 1)));
    assert!(s.is_detached(w()));
    assert_eq!(s.window(w()).unwrap().rows().count(), HISTORY_ROWS);
    let unloaded: Vec<&DeltaKind> = out
        .deltas
        .iter()
        .filter(|d| matches!(d, DeltaKind::MessagesUnloaded { .. }))
        .collect();
    assert_eq!(unloaded.len(), 1, "one unload for the newest 100");

    // Live traffic while detached: held, not shown; one edit and one delete
    // of held rows apply to the held copies.
    for id in total + 1..=total + 3 {
        assert!(s.apply_chat_message(&wire(id), Rev(9)).is_empty());
    }
    let edit: ChatEdited = serde_json::from_value(serde_json::json!({
        "message_id": total + 1, "channel_id": CH, "content": "edited", "edited_at": "t"
    }))
    .unwrap();
    s.apply_chat_edited(&edit);
    let del: ChatDeleted = serde_json::from_value(serde_json::json!({
        "message_id": total + 2, "channel_id": CH
    }))
    .unwrap();
    s.apply_chat_deleted(&del);

    // Page back down to the tail (the server now also lists the live rows
    // except the deleted one).
    let server_total = total;
    let mut out = PageOutcome::default();
    while s.is_detached(w()) {
        let (t, _) = s.begin_page(w(), PageDir::Newer).unwrap();
        out = s.finish_page(t, Ok(&newer_page(t.from, server_total)));
    }
    assert!(!out.revalidate);
    let got = ids(&s);
    assert_eq!(got.last(), Some(&(total + 3)));
    assert!(
        !got.contains(&(total + 2)),
        "the deleted live row stays gone"
    );
    assert!(got.windows(2).all(|p| p[0] < p[1]), "ordered, no duplicate");
    let tail = s
        .window(w())
        .unwrap()
        .rows()
        .find(|r| r.server_id().map(MessageId::get) == Some(total + 1))
        .unwrap();
    assert_eq!(&*tail.content, "edited");
    assert_eq!(s.window(w()).unwrap().rows().count(), HISTORY_ROWS);

    // At the live edge the view releases the history.
    let d = s.release_history(w());
    assert!(
        matches!(d.first(), Some(DeltaKind::MessagesUnloaded { keys, .. }) if keys.len() == HISTORY_ROWS - RESIDENT_ROWS)
    );
    assert_eq!(s.window(w()).unwrap().rows().count(), RESIDENT_ROWS);
    assert_eq!(edges(&s), (HistoryEdge::More, HistoryEdge::End));
}

/// Edge case 1: a revalidation starts while an older page is in flight;
/// the page is dropped instead of landing on the revalidated rows, and the
/// older edge is free to load again.
#[test]
fn a_revalidation_drops_the_page_in_flight() {
    let mut s = opened(500, 100);
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    let r = s.begin_fetch(w()).unwrap();
    assert_eq!(edges(&s).0, HistoryEdge::More);
    let out = s.finish_page(t, Ok(&older_page(t.from, 1)));
    assert_eq!(out, PageOutcome::default());
    assert_eq!(ids(&s), (401..=500).collect::<Vec<_>>());
    let d = s.finish_fetch(r, &[page((402..=501).rev(), true)], true, true, Rev(3));
    assert!(matches!(d.last(), Some(DeltaKind::HistoryChanged { .. })));
    assert!(s.begin_page(w(), PageDir::Older).is_some());
}

/// A message deleted while its older page was in flight does not come back,
/// and a page made only of such rows still moves the cursor on.
#[test]
fn deletes_during_a_page_stay_deleted_and_the_cursor_moves_on() {
    let mut s = opened(300, 100);
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    for id in 101..=200 {
        let del: ChatDeleted = serde_json::from_value(serde_json::json!({
            "message_id": id, "channel_id": CH
        }))
        .unwrap();
        s.apply_chat_deleted(&del);
    }
    let out = s.finish_page(t, Ok(&older_page(t.from, 1)));
    assert!(
        !out.deltas
            .iter()
            .any(|d| matches!(d, DeltaKind::MessagesPrepended { .. })),
        "nothing new to show"
    );
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    assert_eq!(t.from.get(), 101, "next page starts below the deleted ones");
    s.finish_page(t, Ok(&older_page(t.from, 1)));
    assert_eq!(ids(&s).first(), Some(&1));
}

#[test]
fn a_failed_page_can_be_retried_and_live_appends_keep_the_history_cap() {
    let mut s = opened(1_000, 100);
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    let out = s.finish_page(t, Err(()));
    assert_eq!(edges(&s).0, HistoryEdge::Failed);
    assert_eq!(out.deltas.len(), 1);
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    s.finish_page(t, Ok(&older_page(t.from, 1)));
    let before = ids(&s).len();
    assert_eq!(before, 200);
    // History mode: a live message no longer trims to 500.
    for id in 1_001..=1_400 {
        s.apply_chat_message(&wire(id), Rev(5));
    }
    assert_eq!(ids(&s).len(), 600);
}

/// Sending or jumping from a detached window revalidates it: the window
/// becomes the newest page, attached, and held rows are dropped.
#[test]
fn revalidating_a_detached_window_jumps_to_the_present() {
    let total = 2_500;
    let mut s = opened(total, 100);
    while !s.is_detached(w()) {
        let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
        s.finish_page(t, Ok(&older_page(t.from, 1)));
    }
    s.apply_chat_message(&wire(total + 1), Rev(7));
    let r = s.begin_fetch(w()).unwrap();
    let d = s.finish_fetch(
        r,
        &[page((total - 98..=total + 1).rev(), true)],
        true,
        true,
        Rev(8),
    );
    assert_eq!(ids(&s), (total - 98..=total + 1).collect::<Vec<_>>());
    assert!(!s.is_detached(w()));
    assert!(matches!(
        d.last(),
        Some(DeltaKind::HistoryChanged {
            older: HistoryEdge::More,
            newer: HistoryEdge::End,
            ..
        })
    ));
}

/// A page that outlives its window (dropped from the recent cache and
/// opened again) never lands on the new window.
#[test]
fn a_page_outliving_its_window_is_dropped() {
    let mut s = opened(1_000, 100);
    let (old, _) = s.begin_page(w(), PageDir::Older).unwrap();
    for c in 10..=10 + i64::try_from(CACHED_WINDOWS).unwrap() {
        s.open_window(WindowKey(ChannelId::new(c).unwrap()), false);
    }
    s.mark_stale(w(), &[]);
    assert!(s.window(w()).is_none(), "evicted from the cache");
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    s.finish_fetch(t, &[page((901..=1_000).rev(), true)], true, true, Rev(4));
    let (new, _) = s.begin_page(w(), PageDir::Older).unwrap();
    assert_ne!(old.generation, new.generation);
    let stale = s.finish_page(old, Ok(&older_page(old.from, 1)));
    assert_eq!(stale, PageOutcome::default());
    assert_eq!(ids(&s), (901..=1_000).collect::<Vec<_>>());
    s.finish_page(new, Ok(&older_page(new.from, 1)));
    assert_eq!(ids(&s), (801..=1_000).collect::<Vec<_>>());
}

/// Pages older history until the window detaches from the live tail.
fn detached(total: i64) -> DomainState {
    let mut s = opened(total, 100);
    while !s.is_detached(w()) {
        let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
        s.finish_page(t, Ok(&older_page(t.from, 1)));
    }
    s
}

fn send_ok(id: ClientMessageId, message: i64) -> ChatSendOk {
    ChatSendOk {
        message_id: MessageId::new(message).unwrap(),
        timestamp: owncord_proto::payloads::Timestamp("2026-12-16T00:00:01Z".into()),
        client_message_id: Some(id),
        deduplicated: false,
        skipped_attachment_ids: Vec::new(),
    }
}

/// Live rows (the user's own send included) that arrive while a detached
/// window jumps to the present, after the newest page was read, stay.
#[test]
fn a_jump_to_the_present_keeps_live_rows_that_arrive_during_the_read() {
    let total = 3_000;
    let mut s = detached(total);
    let channel = w().0;
    let mine = s
        .outbox_mut()
        .enqueue(channel, "hi", 1_800_000_000_000, [7; 16])
        .unwrap();
    s.echo_appended(mine, channel);
    let t = s.begin_fetch(w()).unwrap();
    // Held: the echo leaves the view, the row waits with the live tail.
    let d = s.apply_chat_send_ok(&send_ok(mine, total + 1), None, Rev(2));
    assert_eq!(
        d,
        vec![DeltaKind::MessageRemoved {
            window: w(),
            key: MessageKey::Local(mine)
        }]
    );
    assert!(s.apply_chat_message(&wire(total + 2), Rev(3)).is_empty());
    // The newest page was read before both.
    s.finish_fetch(
        t,
        &[page((total - 99..=total).rev(), true)],
        true,
        true,
        Rev(4),
    );
    assert!(!s.is_detached(w()));
    let got = ids(&s);
    assert_eq!(got.len(), 102);
    assert_eq!(got[got.len() - 2..], [total + 1, total + 2]);
}

/// A live row at the cap does not cancel an older page in flight.
#[test]
fn a_live_row_at_the_cap_keeps_the_older_page_in_flight() {
    let mut s = opened(1_000, RESIDENT_ROWS as i64);
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    let d = s.apply_chat_message(&wire(1_001), Rev(2));
    assert!(
        !d.iter()
            .any(|d| matches!(d, DeltaKind::MessagesUnloaded { .. })),
        "{d:?}"
    );
    assert_eq!(edges(&s).0, HistoryEdge::Loading);
    let out = s.finish_page(t, Ok(&older_page(t.from, 1)));
    assert!(matches!(out.deltas[0], DeltaKind::MessagesPrepended { .. }));
    assert_eq!(ids(&s), (401..=1_001).collect::<Vec<_>>());
}

/// Held rows dropped past the hold cap: when they are newer than where
/// paging down reattaches, the held rows go and a revalidation reads on;
/// when the pages already brought them, the rest merge and nothing is read.
#[test]
fn dropped_held_rows_revalidate_only_when_they_leave_a_hole() {
    for (server_total, hole) in [(3_000, true), (3_000 + 601, false)] {
        let mut s = detached(3_000);
        for id in 3_001..=3_601 {
            s.apply_chat_message(&wire(id), Rev(2));
        }
        let mut revalidate = false;
        while s.is_detached(w()) {
            let (t, _) = s.begin_page(w(), PageDir::Newer).unwrap();
            revalidate = s
                .finish_page(t, Ok(&newer_page(t.from, server_total)))
                .revalidate;
        }
        assert_eq!(revalidate, hole);
        let last = *ids(&s).last().unwrap();
        assert_eq!(last, if hole { 3_000 } else { 3_601 });
        let got = ids(&s);
        assert!(got.windows(2).all(|p| p[1] == p[0] + 1), "no hole");
    }
}

/// An edit that arrives while a page that read the old text is in flight
/// is applied to the page's row.
#[test]
fn an_edit_racing_a_page_is_kept() {
    let mut s = opened(250, 100);
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    let e: ChatEdited = serde_json::from_value(serde_json::json!({
        "message_id": 120, "channel_id": CH, "content": "edited",
        "edited_at": "2026-12-16T00:00:02Z"
    }))
    .unwrap();
    // Not loaded yet: only a pins list may show it.
    assert_eq!(
        s.apply_chat_edited(&e),
        [DeltaKind::PinsChanged {
            channel: ChannelId::new(CH).unwrap()
        }]
    );
    s.finish_page(t, Ok(&older_page(t.from, 1)));
    let row = s
        .window(w())
        .unwrap()
        .rows()
        .find(|r| r.server_id() == MessageId::new(120))
        .unwrap()
        .clone();
    assert_eq!(&*row.content, "edited");
    assert!(row.edited_at.is_some());
}

/// The first read of a window failed: it says so while online, and the next
/// read starts clean. Offline the reconnect reads it, so nothing is said.
#[test]
fn a_first_read_that_failed_is_said_and_read_again() {
    let mut s = DomainState::new();
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(s.fail_fetch(t, false), None);
    assert!(!s.first_read_failed(w()));

    let t = s.begin_fetch(w()).unwrap();
    assert!(matches!(
        s.fail_fetch(t, true),
        Some(DeltaKind::HistoryChanged {
            older: HistoryEdge::Failed,
            ..
        })
    ));
    assert!(s.first_read_failed(w()));
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(edges(&s).0, HistoryEdge::More, "being read again");
    s.finish_fetch(t, &[page([3, 2, 1], false)], true, true, Rev(1));
    assert_eq!(ids(&s), [1, 2, 3]);

    // A window that holds rows keeps them and says nothing.
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(s.fail_fetch(t, true), None);
    assert_eq!(edges(&s).0, HistoryEdge::End);
}

/// Two drops before a revalidation lands: the second one still fills the gap
/// from where the window was complete, not from the live row that came in
/// between.
#[test]
fn a_lost_revalidation_keeps_where_the_gap_starts() {
    let mut s = opened(600, 100);
    s.connection_lost();
    s.apply_chat_message(&wire(800), Rev(2));
    let first = s.begin_fetch(w()).unwrap();
    assert_eq!(first.gap_from.map(MessageId::get), Some(600));
    s.connection_lost();
    s.apply_chat_message(&wire(801), Rev(3));
    let second = s.begin_fetch(w()).unwrap();
    assert_eq!(second.gap_from.map(MessageId::get), Some(600));
    assert_eq!(second.recheck_from, None, "a resume replays changes");
}

#[test]
fn rows_the_revalidation_did_not_read_go_when_changes_were_missed() {
    let mut s = opened(600, 100);
    s.frames_lost();
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(t.recheck_from.map(MessageId::get), Some(501));
    // The newest page only: the older rows were not read again.
    s.finish_fetch(t, &[page((551..=650).rev(), true)], true, true, Rev(2));
    assert_eq!(ids(&s), (551..=650).collect::<Vec<_>>());
    assert_eq!(edges(&s).0, HistoryEdge::More);
}

#[test]
fn a_newest_message_deleted_while_away_does_not_stay() {
    let mut s = opened(100, 100);
    s.mark_stale(w(), &[]);
    let t = s.begin_fetch(w()).unwrap();
    s.apply_chat_message(&wire(101), Rev(2));
    s.finish_fetch(t, &[page((1..=99).rev(), false)], true, true, Rev(3));
    assert_eq!(
        ids(&s),
        (1..=99).chain([101]).collect::<Vec<_>>(),
        "100 was deleted, 101 arrived during the read"
    );
}

#[test]
fn a_hint_newer_than_the_window_asks_for_one_read() {
    let mut s = opened(100, 100);
    s.hint_activity(w(), MessageId::new(100).unwrap());
    assert!(!s.take_behind(w()), "already held");
    s.hint_activity(w(), MessageId::new(101).unwrap());
    assert!(s.take_behind(w()));
    assert!(!s.take_behind(w()));
    let t = s.begin_fetch(w()).unwrap();
    s.hint_activity(w(), MessageId::new(101).unwrap());
    assert!(!s.take_behind(w()), "not while a read runs");
    s.finish_fetch(t, &[page((1..=100).rev(), false)], true, true, Rev(2));
    assert!(s.take_behind(w()), "the read did not bring it");
}

#[test]
fn an_emptied_conversation_keeps_no_ghost() {
    let mut s = opened(3, 3);
    s.mark_stale(w(), &[]);
    let t = s.begin_fetch(w()).unwrap();
    s.finish_fetch(t, &[page([], false)], true, true, Rev(2));
    assert_eq!(ids(&s), Vec::<i64>::new());
    assert_eq!(edges(&s).0, HistoryEdge::End);
}

#[test]
fn history_written_while_away_from_an_empty_channel_can_be_loaded() {
    let mut s = DomainState::new();
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    s.finish_fetch(t, &[page([], false)], true, true, Rev(1));
    s.mark_stale(w(), &[]);
    let t = s.begin_fetch(w()).unwrap();
    s.finish_fetch(t, &[page((51..=150).rev(), true)], true, true, Rev(2));
    assert_eq!(edges(&s).0, HistoryEdge::More);
}

#[test]
fn a_hinted_message_below_a_newer_live_row_is_still_missed() {
    let mut s = opened(100, 100);
    s.apply_chat_message(&wire(102), Rev(2));
    s.hint_activity(w(), MessageId::new(101).unwrap());
    assert!(s.take_behind(w()));
    s.connection_lost();
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(t.gap_from.map(MessageId::get), Some(100));
}

#[test]
fn a_resume_makes_a_whole_dm_window_whole_again() {
    let mut s = DomainState::new();
    s.open_window(w(), true);
    let t = s.begin_fetch(w()).unwrap();
    s.finish_fetch(t, &[page([2, 1], false)], true, true, Rev(1));
    s.connection_lost();
    s.dms_replayed();
    s.apply_chat_message(&wire(3), Rev(2));
    assert_eq!(
        s.begin_fetch(w()).unwrap().gap_from.map(MessageId::get),
        Some(3)
    );
}

/// A message this build cannot read is still on the server: a re-read keeps
/// the row held for it, and the older edge starts below it.
#[test]
fn an_unreadable_message_in_a_page_is_not_taken_as_deleted() {
    let mut s = opened(3, 3);
    let readable = |id: i64| {
        serde_json::json!({
            "id": id, "channel_id": CH,
            "user": {"id": 2, "username": "u2"},
            "content": "m", "timestamp": "2026-12-16T00:00:00Z"
        })
    };
    let p: MessagePage = serde_json::from_value(serde_json::json!({
        "messages": [readable(3), {"id": 2}, readable(1)],
        "has_more": false
    }))
    .unwrap();
    assert_eq!(p.ids().count(), 3);
    let t = s.begin_fetch(w()).unwrap();
    s.finish_fetch(t, &[p], true, true, Rev(2));
    assert_eq!(ids(&s), [1, 2, 3]);
}

/// The view holds the same rows as the recent cache, so it is told what the
/// cache trims or drops.
#[test]
fn a_hidden_window_trimmed_or_dropped_tells_the_view() {
    let gone = |d: &[DeltaKind]| {
        d.iter()
            .filter_map(|d| match d {
                DeltaKind::MessagesUnloaded { window, keys } if *window == w() => Some(keys.len()),
                _ => None,
            })
            .sum::<usize>()
    };
    let mut s = opened(1_000, 300);
    let trimmed = s.mark_stale(w(), &[]);
    assert_eq!(gone(&trimmed), 300 - CACHED_ROWS);
    for c in 10..=10 + i64::try_from(CACHED_WINDOWS).unwrap() {
        s.open_window(WindowKey(ChannelId::new(c).unwrap()), false);
    }
    let dropped = s.mark_stale(w(), &[]);
    assert!(s.window(w()).is_none());
    assert_eq!(gone(&dropped), CACHED_ROWS);
    let loading = DeltaKind::HistoryChanged {
        window: w(),
        older: HistoryEdge::More,
        newer: HistoryEdge::End,
    };
    assert!(dropped.contains(&loading), "not an empty channel");
}
