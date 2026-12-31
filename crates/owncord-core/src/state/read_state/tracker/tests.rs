use std::time::Duration;

use owncord_proto::payloads::{ActivityEntry, ChatMessage, ReadState, ReadyChannel, ReadyThread};
use owncord_proto::{ChannelId, MessageId, UserId};
use serde_json::json;
use tokio::time::Instant;

use super::{MARK_ANSWER, MARK_BATCH, MARK_INTERVAL, ReadPanes, ReadTracker, UNREAD_CAP};
use crate::delta::DeltaKind;
use crate::rows::UnreadRow;

fn c(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}
fn mid(n: i64) -> Option<MessageId> {
    MessageId::new(n)
}
fn me() -> UserId {
    UserId::new(1).unwrap()
}

fn channel(id: i64, unread: u32, mentions: u32, last_read: i64, last: i64) -> ReadyChannel {
    serde_json::from_value(json!({
        "id": id, "name": format!("c{id}"), "type": "text", "position": id,
        "unread_count": unread, "mention_count": mentions,
        "last_read_message_id": last_read, "last_message_id": last
    }))
    .unwrap()
}

fn message(id: i64, ch: i64, user: i64, extra: serde_json::Value) -> ChatMessage {
    let mut v = json!({
        "id": id, "channel_id": ch,
        "user": {"id": user, "username": format!("u{user}")},
        "content": "x", "timestamp": "2026-12-17T00:00:00Z"
    });
    if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    serde_json::from_value(v).unwrap()
}

fn row(t: &ReadTracker, ch: i64) -> UnreadRow {
    t.get(c(ch)).unwrap()
}

fn panes(main: Option<i64>, reading: bool) -> ReadPanes {
    let main = main.map(c);
    ReadPanes {
        reading: [main.filter(|_| reading), None, None],
        live: [main, None, None],
    }
}

#[test]
fn ready_sets_counters_and_a_channel_without_them_has_no_row() {
    let mut t = ReadTracker::new();
    let mut forum: ReadyChannel = serde_json::from_value(json!({
        "id": 9, "name": "f", "type": "forum", "position": 9
    }))
    .unwrap();
    forum.unread_count = None;
    let d = t.ready(&[channel(1, 3, 1, 10, 13), forum]);
    assert_eq!(d.len(), 1);
    assert_eq!(row(&t, 1).unread, 3);
    assert_eq!(row(&t, 1).last_read, mid(10));
    assert!(t.get(c(9)).is_none());
    // The same ready again changes nothing.
    assert!(t.ready(&[channel(1, 3, 1, 10, 13)]).is_empty());
    // A channel gone from ready loses its row.
    t.ready(&[]);
    assert!(t.get(c(1)).is_none());
}

/// Edge case: the connection drops between Mark as Read and the mark, so
/// the next `ready` still counts what the mark reads.
#[test]
fn a_channel_marked_read_offline_stays_read_after_the_reconnect() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 3, 1, 10, 13), channel(2, 0, 0, 7, 7)]);
    assert!(t.mark(c(2)).is_none(), "nothing to read");
    let d = t.mark(c(1));
    assert!(matches!(d, Some(DeltaKind::UnreadChanged { unread, .. })
        if (unread.unread, unread.mentions, unread.last_read) == (0, 0, mid(13))));
    assert!(t.mark(c(1)).is_none());

    let same = [channel(1, 3, 1, 10, 13), channel(2, 0, 0, 7, 7)];
    assert!(t.ready(&same).is_empty());
    let marks = t.take_marks(Instant::now());
    assert_eq!(marks, vec![(c(1), MessageId::new(13).unwrap())]);
    // Written once, the server's count stands again.
    t.ready(&[channel(1, 1, 0, 13, 14)]);
    assert_eq!(row(&t, 1).unread, 1);
    // One newer than the mark is still unread.
    t.mark(c(1));
    t.ready(&[channel(1, 2, 0, 13, 15)]);
    assert_eq!(row(&t, 1).unread, 2);
}

/// Edge case: reading a channel waits for its window to show rows, reads
/// it only up to the newest row shown, and marks are paced and batched.
#[test]
fn reading_follows_what_the_window_shows_and_marks_are_paced() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 3, 1, 10, 13), channel(2, 2, 0, 0, 7)]);
    t.set_panes(panes(Some(1), true));
    // Window not live yet: nothing changes.
    assert!(sync(&mut t, None).is_none());
    assert_eq!(row(&t, 1).unread, 3);
    // It shows up to 12 of 13: read to 12, badge stays.
    sync(&mut t, mid(12));
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_read), (3, mid(12)));
    // Up to the newest: badge clears.
    let d = sync(&mut t, mid(13));
    assert!(matches!(d, Some(DeltaKind::UnreadChanged { unread, .. })
        if unread.unread == 0 && unread.mentions == 0 && unread.last_read == mid(13)));
    let t0 = Instant::now();
    assert_eq!(t.take_marks(t0), vec![(c(1), MessageId::new(13).unwrap())]);
    assert_eq!(t.next_mark_at(), Some(t0 + MARK_ANSWER));
    // A message while reading counts nothing; the next sync reads it.
    t.message(&message(14, 1, 2, json!({})), Some(me()), false);
    assert_eq!(row(&t, 1).unread, 0);
    sync(&mut t, mid(14));
    t.set_panes(panes(Some(2), true));
    sync(&mut t, mid(7));
    assert!(t.take_marks(t0 + Duration::from_millis(500)).is_empty());
    assert_eq!(t.next_mark_at(), Some(t0 + MARK_INTERVAL));
    // A message in channel 1 after leaving it is not covered by its mark.
    t.message(&message(15, 1, 2, json!({})), Some(me()), false);
    assert_eq!(
        t.take_marks(t0 + MARK_INTERVAL),
        vec![
            (c(1), MessageId::new(14).unwrap()),
            (c(2), MessageId::new(7).unwrap())
        ]
    );
    assert_eq!(row(&t, 1).unread, 1);
}

/// A reader who scrolls through unread messages reads as far as was seen:
/// the pointer only moves forward and the counters wait for the server,
/// except at the newest message.
#[test]
fn seen_reads_part_of_a_channel_and_never_goes_back() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 20, 2, 10, 30)]);
    assert!(t.seen(c(1), mid(15).unwrap()).is_some());
    let r = row(&t, 1);
    assert_eq!((r.unread, r.mentions, r.last_read), (20, 2, mid(15)));
    assert!(t.seen(c(1), mid(12).unwrap()).is_none());
    let now = Instant::now();
    assert_eq!(t.take_marks(now), [(c(1), mid(15).unwrap())]);

    assert!(t.seen(c(1), mid(30).unwrap()).is_some());
    let r = row(&t, 1);
    assert_eq!((r.unread, r.mentions, r.last_read), (0, 0, mid(30)));
    assert!(t.seen(c(9), mid(3).unwrap()).is_none(), "no counters");
}

/// Scrolling on after Mark Unread does not read what was marked.
#[test]
fn nothing_seen_in_a_held_channel_is_read() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 20, 0, 10, 30)]);
    t.set_panes(panes(Some(1), false));
    t.hold(c(1));
    assert!(t.seen(c(1), mid(15).unwrap()).is_none());
    assert_eq!(t.next_mark_at(), None);
    assert_eq!(row(&t, 1).last_read, mid(10));
}

/// Mark as Read ends the hold of Mark Unread, and so does going to another
/// server.
#[test]
fn marking_as_read_or_leaving_the_server_ends_a_hold() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 2, 0, 10, 12)]);
    t.set_panes(panes(Some(1), true));
    t.hold(c(1));
    assert!(t.mark(c(1)).is_some());
    t.message(&message(13, 1, 2, json!({})), Some(me()), false);
    sync(&mut t, mid(13));
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_read), (0, mid(13)));

    t.hold(c(1));
    assert!(!t.is_reading(c(1)));
    t.release_all();
    assert!(t.is_reading(c(1)));
}

#[test]
fn marks_go_out_in_batches_and_a_failed_one_is_queued_again() {
    let mut t = ReadTracker::new();
    let chans: Vec<_> = (1..=6).map(|i| channel(i, 1, 0, 0, 10 + i)).collect();
    t.ready(&chans);
    for i in 1..=6 {
        t.set_panes(panes(Some(i), true));
        sync(&mut t, mid(10 + i));
    }
    let t0 = Instant::now();
    let first = t.take_marks(t0);
    assert_eq!(first.len(), MARK_BATCH);
    let (fc, fid) = first[0];
    t.requeue(fc, fid);
    let rest = t.take_marks(t0 + MARK_INTERVAL);
    assert_eq!(rest.len(), 3);
    assert!(rest.contains(&(fc, fid)));
}

#[test]
fn a_written_mark_goes_out_again_until_the_server_confirms_it() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 2, 0, 10, 20), channel(2, 2, 0, 10, 30)]);
    assert!(t.mark(c(1)).is_some());
    assert!(t.mark(c(2)).is_some());
    let t0 = Instant::now();
    assert_eq!(t.take_marks(t0).len(), 2);
    t.read_state(&ReadState {
        channel_id: c(1),
        last_read_message_id: 20,
        unread_count: 0,
        mention_count: 0,
    });
    t.connection_lost();
    t.connection_lost();
    assert_eq!(t.take_last_marks(), [(c(2), mid(30).unwrap())]);
}

/// The server drops marks over its rate without a word: one that got no
/// answer goes out once more, and not for ever.
#[test]
fn an_unanswered_mark_goes_out_once_more() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 2, 0, 10, 20), channel(2, 2, 0, 10, 30)]);
    t.mark(c(1));
    t.mark(c(2));
    let t0 = Instant::now();
    assert_eq!(t.take_marks(t0).len(), 2);
    t.read_state(&ReadState {
        channel_id: c(1),
        last_read_message_id: 20,
        unread_count: 0,
        mention_count: 0,
    });
    assert_eq!(t.next_mark_at(), Some(t0 + MARK_ANSWER));
    assert!(t.take_marks(t0 + MARK_INTERVAL).is_empty());
    let late = t0 + MARK_ANSWER;
    assert_eq!(t.take_marks(late), [(c(2), mid(30).unwrap())]);
    assert_eq!(t.next_mark_at(), None);
    assert!(t.take_marks(late + MARK_ANSWER).is_empty());
}

#[test]
fn live_messages_count_unread_only_and_own_messages_read() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 1, 10, 10)]);
    t.set_panes(panes(Some(1), false));
    // Mentions are never counted locally: mention_count owns them.
    t.message(
        &message(
            11,
            1,
            2,
            json!({"mentions": [1], "mentions_everyone": true}),
        ),
        Some(me()),
        false,
    );
    assert_eq!((row(&t, 1).unread, row(&t, 1).mentions), (1, 1));
    // A replay of a known message counts nothing.
    assert!(
        t.message(&message(11, 1, 2, json!({})), Some(me()), false)
            .is_none()
    );
    // Own message: read up to it.
    t.message(&message(13, 1, 1, json!({})), Some(me()), false);
    assert_eq!(
        row(&t, 1),
        UnreadRow {
            unread: 0,
            mentions: 0,
            last_read: mid(13),
            last_message: mid(13)
        }
    );
}

/// Edge case: `mention_count` sets the total except for the channel being
/// read, and `read_state` replaces outright but keeps that channel clear.
#[test]
fn mention_count_and_read_state_respect_the_channel_being_read() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 2, 10, 10), channel(2, 0, 0, 0, 5)]);
    t.set_panes(panes(Some(1), false));
    t.mention_count(c(1), 5);
    assert_eq!(row(&t, 1).mentions, 5);
    t.mention_count(c(2), 4);
    assert_eq!(row(&t, 2).mentions, 4);
    t.set_panes(panes(Some(1), true));
    sync(&mut t, mid(10));
    assert!(t.mention_count(c(1), 7).is_empty());
    let rs = |ch: i64, ptr: i64, unread: u32, mentions: u32| ReadState {
        channel_id: c(ch),
        last_read_message_id: ptr,
        unread_count: unread,
        mention_count: mentions,
    };
    t.read_state(&rs(1, 8, 3, 1));
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_read), (0, mid(8)));
    t.read_state(&rs(2, 0, 250, 0));
    assert_eq!(
        (row(&t, 2).unread, row(&t, 2).last_read),
        (UNREAD_CAP, None)
    );
    assert!(t.read_state(&rs(3, 1, 1, 1)).is_empty());
}

/// Edge case: a channel marked unread while it is on screen stays unread
/// until the reader was away and sees a new message, or leaves it.
#[test]
fn a_channel_marked_unread_is_held_until_the_reader_comes_back() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 1, 0, 12, 13)]);
    t.set_panes(panes(Some(1), true));
    sync(&mut t, mid(13));
    t.hold(c(1));
    assert_eq!(t.next_mark_at(), None, "the mark not sent yet is dropped");
    t.requeue(c(1), MessageId::new(13).unwrap());
    assert_eq!(t.next_mark_at(), None);
    t.read_state(&ReadState {
        channel_id: c(1),
        last_read_message_id: 11,
        unread_count: 2,
        mention_count: 1,
    });
    assert_eq!((row(&t, 1).unread, row(&t, 1).mentions), (2, 1));
    assert!(
        sync(&mut t, mid(13)).is_none(),
        "looking at it reads nothing"
    );
    // Never away: a new message counts too.
    t.message(&message(14, 1, 2, json!({})), Some(me()), false);
    assert_eq!(row(&t, 1).unread, 3);
    // Away and back is not enough, a message that then arrives is.
    t.set_panes(panes(Some(1), false));
    t.set_panes(panes(Some(1), true));
    assert!(sync(&mut t, mid(14)).is_none());
    t.message(&message(15, 1, 2, json!({})), Some(me()), false);
    sync(&mut t, mid(15));
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_read), (0, mid(15)));

    // Leaving ends it: coming back reads the channel.
    t.hold(c(1));
    t.set_panes(panes(Some(2), true));
    t.set_panes(panes(Some(1), true));
    assert!(t.is_reading(c(1)));
    // So does sending, and a mark that did not happen.
    t.hold(c(1));
    t.message(&message(16, 1, 1, json!({})), Some(me()), false);
    assert!(t.is_reading(c(1)));
    t.hold(c(1));
    t.release(c(1));
    assert!(t.is_reading(c(1)));
}

#[test]
fn activity_counts_once_per_new_message_and_skips_what_is_read() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 0, 10, 10), channel(2, 99, 0, 0, 5)]);
    t.set_panes(panes(Some(1), true));
    let e = |ch: i64, id: i64| ActivityEntry {
        channel_id: c(ch),
        message_id: MessageId::new(id).unwrap(),
        author_id: Some(UserId::new(9).unwrap()),
        mentions_you: false,
        mentions_everyone: false,
    };
    assert!(t.activity(&[e(1, 20)]).is_empty(), "being read");
    // Written just before the channel opened, with the window elsewhere.
    t.set_panes(panes(Some(1), false));
    t.activity(&[e(1, 20)]);
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_message), (1, mid(20)));
    t.activity(&[e(2, 6), e(2, 6), e(2, 4)]);
    assert_eq!(row(&t, 2).unread, UNREAD_CAP);
    t.activity(&[e(2, 7)]);
    assert_eq!(row(&t, 2).unread, UNREAD_CAP);
    assert_eq!(row(&t, 2).last_message, mid(7));
}

/// Marked unread on another device, and its messages deleted before this one
/// heard of any.
#[test]
fn an_empty_channel_is_read_once_it_is_open() {
    let mut t = ReadTracker::new();
    let marked = UnreadRow {
        unread: 1,
        ..UnreadRow::default()
    };
    t.seed(c(1), marked);
    t.set_panes(panes(Some(1), true));
    t.sync(c(1), None);
    assert_eq!(row(&t, 1).unread, 0);
    t.seed(
        c(1),
        UnreadRow {
            last_message: mid(5),
            ..marked
        },
    );
    t.sync(c(1), None);
    assert_eq!(row(&t, 1).unread, 1, "it is still to come");
}

#[test]
fn a_removed_channel_drops_its_queued_mark() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 3, 0, 0, 3)]);
    t.set_panes(panes(Some(1), true));
    sync(&mut t, mid(3));
    t.channel_gone(c(1));
    assert_eq!(t.next_mark_at(), None);
    assert!(t.take_marks(Instant::now()).is_empty());
}

/// A warm-start row for a channel that `ready` lists without counters is
/// shown as read, not left at its old count.
#[test]
fn ready_zeroes_a_seeded_row_the_server_no_longer_counts() {
    let mut t = ReadTracker::new();
    let seeded = UnreadRow {
        unread: 4,
        ..UnreadRow::default()
    };
    assert!(t.seed(c(9), seeded).is_some());
    let forum: ReadyChannel = serde_json::from_value(json!({
        "id": 9, "name": "f", "type": "forum", "position": 9
    }))
    .unwrap();
    let d = t.ready(&[forum, channel(1, 0, 0, 0, 0)]);
    assert!(d.contains(&DeltaKind::UnreadChanged {
        channel: c(9),
        unread: UnreadRow::default(),
    }));
    assert_eq!(t.get(c(9)), None);
}

/// Syncs the first conversation being read.
fn sync(t: &mut ReadTracker, shown: Option<MessageId>) -> Option<DeltaKind> {
    let c = t.reading().next()?;
    t.sync(c, shown)
}

/// Edge case: the main pane and the DM popup are read at the same time;
/// each keeps its own badge at zero, and leaving the popup's bottom counts
/// its messages again.
#[test]
fn the_main_pane_and_the_dm_popup_are_read_together() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 2, 0, 10, 12), channel(2, 1, 0, 0, 7)]);
    t.set_panes(ReadPanes {
        reading: [Some(c(1)), Some(c(2)), None],
        live: [Some(c(1)), None, Some(c(2))],
    });
    t.sync(c(1), mid(12));
    t.sync(c(2), mid(7));
    assert_eq!((row(&t, 1).unread, row(&t, 2).unread), (0, 0));
    t.message(&message(8, 2, 3, json!({})), Some(me()), false);
    assert_eq!(row(&t, 2).unread, 0);
    t.set_panes(ReadPanes {
        reading: [Some(c(1)), None, None],
        live: [Some(c(1)), None, Some(c(2))],
    });
    t.message(&message(9, 2, 3, json!({})), Some(me()), false);
    assert_eq!(row(&t, 2).unread, 1);
    assert!(t.sync(c(2), mid(9)).is_none());
}

fn thread(id: i64, unread: u32, mentions: u32, last: i64) -> ReadyThread {
    serde_json::from_value(json!({
        "thread": {
            "id": id, "parent_id": 1, "name": "t", "owner_id": 1,
            "starter_message_id": 5, "archived": false, "locked": false,
            "auto_archive_minutes": 1440, "message_count": 0,
            "last_message_at": null, "created_at": "2026-12-19T00:00:00Z"
        },
        "unread_count": unread, "mention_count": mentions,
        "last_read_message_id": 0, "last_message_id": last
    }))
    .unwrap()
}

/// Edge case: the channels of a `ready` say nothing about threads, so they
/// leave a followed thread's counters alone; only the thread list, an
/// unfollow or the thread's end drops them.
#[test]
fn followed_threads_keep_counters_of_their_own() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 0, 10, 10)]);
    t.ready_threads(&[thread(50, 2, 1, 20), thread(51, 200, 0, 30)]);
    assert_eq!((row(&t, 50).unread, row(&t, 50).mentions), (2, 1));
    assert_eq!(row(&t, 51).unread, UNREAD_CAP);
    assert!(t.ready(&[channel(1, 0, 0, 10, 10)]).is_empty());
    assert_eq!(row(&t, 50).unread, 2);

    let hint = |id, ch| -> ActivityEntry {
        serde_json::from_value(json!({
            "channel_id": ch, "message_id": id, "author_id": 9,
            "mentions_you": false, "mentions_everyone": false
        }))
        .unwrap()
    };
    assert_eq!(t.activity(&[hint(21, 50), hint(22, 60)]).len(), 1);
    assert_eq!(row(&t, 50).unread, 3);
    assert!(t.get(c(60)).is_none(), "a thread nobody follows");

    // Followed again: what was counted stays.
    assert!(t.follow(c(50), false).is_none());
    assert_eq!(row(&t, 50).unread, 3);
    let gone = t.unfollow(c(50));
    assert!(matches!(gone, Some(DeltaKind::UnreadChanged { unread, .. })
        if unread == UnreadRow::default()));
    assert!(t.get(c(50)).is_none() && t.unfollow(c(50)).is_none());

    // Marked while offline: the badge stays away until the mark is out.
    t.mark(c(51));
    t.ready_threads(&[thread(51, 200, 0, 30)]);
    assert_eq!(row(&t, 51).unread, 0);

    t.ready_threads(&[]);
    assert!(t.get(c(51)).is_none());
}

/// The first mention in a thread nobody here follows: the server may tell
/// the hint and the total before the follow it brings. Edge case: the thread
/// was read on another device meanwhile.
#[test]
fn a_mention_told_before_the_follow_counts() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 0, 10, 10)]);
    let hint: ActivityEntry = serde_json::from_value(json!({
        "channel_id": 50, "message_id": 20, "author_id": 9,
        "mentions_you": true, "mentions_everyone": false
    }))
    .unwrap();
    assert!(t.activity(&[hint]).is_empty() && t.mention_count(c(50), 1).is_empty());
    assert!(t.get(c(50)).is_none(), "nothing before the follow");
    assert!(t.follow(c(50), false).is_some());
    assert_eq!((row(&t, 50).unread, row(&t, 50).mentions), (1, 1));
    assert!(t.mark(c(50)).is_some());
    assert_eq!(row(&t, 50).mentions, 0);
    assert_eq!(t.take_marks(Instant::now()), [(c(50), mid(20).unwrap())]);

    t.mention_count(c(51), 1);
    t.read_state(
        &serde_json::from_value(json!({
            "channel_id": 51, "last_read_message_id": 21,
            "unread_count": 0, "mention_count": 0
        }))
        .unwrap(),
    );
    t.follow(c(51), false);
    let read = UnreadRow {
        last_read: mid(21),
        last_message: mid(21),
        ..UnreadRow::default()
    };
    assert_eq!(row(&t, 51), read);
}

/// The open thread is read beside the main pane.
#[test]
fn the_open_thread_is_read_to_its_newest_reply() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 0, 10, 10)]);
    t.ready_threads(&[thread(50, 2, 1, 20)]);
    t.set_panes(ReadPanes {
        reading: [Some(c(1)), None, Some(c(50))],
        live: [Some(c(1)), Some(c(50)), None],
    });
    t.sync(c(50), mid(20));
    assert_eq!((row(&t, 50).unread, row(&t, 50).mentions), (0, 0));
    assert_eq!(
        t.take_marks(Instant::now()),
        [(c(50), MessageId::new(20).unwrap())]
    );
}

/// Marking as read clears counts that stayed behind too, and tells the
/// server only about channels with something newer than what was read.
#[test]
fn marking_as_read_clears_what_was_read_already() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 2, 1, 5, 5), channel(2, 3, 0, 5, 8)]);
    assert!(t.mark(c(1)).is_some() && t.mark(c(2)).is_some());
    assert_eq!((row(&t, 1).unread, row(&t, 1).mentions), (0, 0));
    assert_eq!(row(&t, 2).unread, 0);
    let marks = t.take_marks(Instant::now());
    assert_eq!(marks.len(), 1);
}

/// A Mark Unread the server refuses, or one the reader takes back before its
/// answer: the mark that waited goes out after all.
#[test]
fn a_mark_unread_that_comes_to_nothing_leaves_the_channel_read() {
    for taken_back in [false, true] {
        let mut t = ReadTracker::new();
        t.ready(&[channel(1, 2, 0, 1, 3)]);
        t.set_panes(panes(Some(1), true));
        sync(&mut t, mid(3));
        t.hold(c(1));
        assert_eq!(t.next_mark_at(), None);
        if taken_back {
            t.mark(c(1));
        } else {
            t.release(c(1));
        }
        assert_eq!(
            t.take_marks(Instant::now()),
            [(c(1), MessageId::new(3).unwrap())]
        );
        // One that did happen brings nothing back.
        t.hold(c(1));
        t.release(c(1));
        assert_eq!(t.next_mark_at(), None);
    }
}

/// The word that a thread is followed may come after an own reply there:
/// what the reply read is not counted.
#[test]
fn an_own_reply_before_the_follow_reads_the_thread() {
    let mut t = ReadTracker::new();
    t.message(&message(22, 62, 9, json!({})), Some(me()), true);
    t.mention_count(c(62), 1);
    t.message(&message(23, 62, 1, json!({})), Some(me()), false);
    t.follow(c(62), false);
    let r = row(&t, 62);
    assert_eq!((r.unread, r.mentions, r.last_message), (0, 0, mid(23)));

    // What comes after the reply counts.
    t.message(&message(24, 63, 1, json!({})), Some(me()), false);
    t.mention_count(c(63), 1);
    t.follow(c(63), false);
    assert_eq!(row(&t, 63).mentions, 1);
}

/// Edge case: messages that others sent after the viewer's own come before
/// it. They stay unread, and what was before it is read.
#[test]
fn an_own_message_that_comes_late_leaves_the_later_ones_unread() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 3, 0, 7, 10)]);
    for id in [12, 13] {
        t.message(&message(id, 1, 2, json!({})), Some(me()), false);
    }
    assert_eq!(row(&t, 1).unread, 5);
    t.message(&message(11, 1, 1, json!({})), Some(me()), false);
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_read), (2, mid(11)));
}

/// Edge case: the pointer that a `ready` or a DM list told covers a message
/// that comes only after Mark Unread moved it back.
#[test]
fn an_own_message_known_as_read_does_not_undo_mark_unread() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 1, 0, 12, 13)]);
    let dm = UnreadRow {
        unread: 1,
        last_read: mid(12),
        last_message: mid(13),
        ..UnreadRow::default()
    };
    t.seed(c(2), dm);
    for ch in [1, 2] {
        t.hold(c(ch));
        t.read_state(&ReadState {
            channel_id: c(ch),
            last_read_message_id: 11,
            unread_count: 2,
            mention_count: 0,
        });
        t.message(&message(12, ch, 1, json!({})), Some(me()), false);
        assert_eq!((row(&t, ch).unread, row(&t, ch).last_read), (2, mid(11)));
        t.message(&message(14, ch, 1, json!({})), Some(me()), false);
        assert_eq!(row(&t, ch).unread, 0, "a later one was written since");
    }
}

/// What a read of the end of a channel shows: ids, and which are the viewer's.
fn found(t: &mut ReadTracker, ch: i64, ids: &[i64], mine: &[i64]) -> Option<DeltaKind> {
    let rows = ids.iter().map(|id| (mid(*id).unwrap(), mine.contains(id)));
    t.found(c(ch), rows)
}

#[test]
fn a_message_only_a_read_shows_counts_once() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 1, 0, 9, 10), channel(2, 0, 0, 0, 0)]);
    t.set_panes(panes(Some(1), false));
    assert!(found(&mut t, 1, &[8, 9, 10], &[]).is_none(), "all heard of");
    assert!(found(&mut t, 1, &[9, 10, 12, 13], &[]).is_some());
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_message), (3, mid(13)));
    // Read again, and told live after all.
    assert!(found(&mut t, 1, &[12, 13], &[]).is_none());
    assert!((t.message(&message(13, 1, 2, json!({})), Some(me()), false)).is_none());
    // A channel that was empty.
    assert!(found(&mut t, 2, &[14], &[]).is_some());
    assert_eq!(row(&t, 2).unread, 1);
    // The channel being read counts nothing; its rows are read instead.
    t.set_panes(panes(Some(1), true));
    assert!(found(&mut t, 1, &[13, 15], &[]).is_none());
    // Marking it as read covers what was found.
    t.set_panes(panes(Some(2), false));
    t.mark(c(1));
    assert_eq!(t.take_marks(Instant::now()), [(c(1), mid(13).unwrap())]);
}

/// The server reads a channel for who writes in it, so only what comes after
/// an own message of another device is new.
#[test]
fn what_comes_before_an_own_message_is_not_new() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 0, 10, 10)]);
    assert!(found(&mut t, 1, &[10, 11, 12], &[12]).is_none());
    assert!(found(&mut t, 1, &[10, 11, 12, 13], &[12]).is_some());
    assert_eq!(row(&t, 1).unread, 1);
}

#[test]
fn the_history_of_a_thread_followed_just_now_is_not_new() {
    let mut t = ReadTracker::new();
    t.follow(c(7), true);
    assert!(found(&mut t, 7, &[10, 11], &[]).is_none());
    assert_eq!(row(&t, 7).unread, 0);
}

/// Edge case: after a resume the read of the channel lands before the replayed
/// messages, and only those say whom they mention.
#[test]
fn a_mention_replayed_after_the_read_that_showed_it_counts_once() {
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 0, 10, 10)]);
    t.set_panes(panes(Some(1), false));
    // Two reads found something.
    found(&mut t, 1, &[10, 11], &[]);
    found(&mut t, 1, &[10, 11, 12], &[]);
    let replayed = message(11, 1, 2, json!({"mentions": [1]}));
    assert!(t.message(&replayed, Some(me()), true).is_some());
    assert!(t.message(&replayed, Some(me()), true).is_none());
    assert_eq!((row(&t, 1).unread, row(&t, 1).mentions), (2, 1));
    // The server's total says it all, also about what was found.
    t.mention_count(c(1), 2);
    let other = message(12, 1, 2, json!({"mentions": [1]}));
    assert!(t.message(&other, Some(me()), true).is_none());
    assert_eq!((row(&t, 1).unread, row(&t, 1).mentions), (2, 2));
}

/// Edge case: the read of the channel overtakes the socket, whose counters
/// and messages are from before it.
#[test]
fn what_the_socket_says_late_does_not_undo_what_a_read_found() {
    let told = |last_read, unread_count| ReadState {
        channel_id: c(1),
        last_read_message_id: last_read,
        unread_count,
        mention_count: 0,
    };
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 0, 10, 10)]);
    t.set_panes(panes(Some(1), false));
    found(&mut t, 1, &[10, 11, 12], &[11]);
    assert_eq!(row(&t, 1).unread, 1);
    // The viewer wrote 11 on another device, before 12 came.
    t.read_state(&told(11, 0));
    assert_eq!(row(&t, 1).unread, 1);
    for (id, user) in [(11, 1), (12, 2)] {
        assert!((t.message(&message(id, 1, user, json!({})), Some(me()), false)).is_none());
    }
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_message), (1, mid(12)));
    // Counters that say something is unread are the server's word.
    found(&mut t, 1, &[12, 13], &[]);
    assert_eq!(row(&t, 1).unread, 2);
    t.read_state(&told(12, 1));
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_message), (1, mid(13)));
}

/// Edge case: the read overtakes counters that count an older message only.
/// The next ones, with nothing unread, are from before the new message too.
#[test]
fn counters_with_something_unread_may_be_from_before_what_a_read_found() {
    let told = |last_read, unread_count| ReadState {
        channel_id: c(1),
        last_read_message_id: last_read,
        unread_count,
        mention_count: 0,
    };
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 0, 4, 4)]);
    t.set_panes(panes(Some(1), false));
    found(&mut t, 1, &[4, 5], &[]);
    // Message 4 was marked unread, and read again on another device.
    t.read_state(&told(3, 1));
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_message), (1, mid(5)));
    t.read_state(&told(4, 0));
    assert_eq!(row(&t, 1).unread, 1);
    assert!((t.message(&message(5, 1, 2, json!({})), Some(me()), false)).is_none());
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_message), (1, mid(5)));
    // Counters that may count it do not count it twice.
    found(&mut t, 1, &[5, 6], &[]);
    t.read_state(&told(4, 2));
    assert!((t.message(&message(6, 1, 2, json!({})), Some(me()), false)).is_none());
    assert_eq!((row(&t, 1).unread, row(&t, 1).last_message), (2, mid(6)));
}

/// Edge case: the read of a channel finds an own message of another device
/// and newer ones, and the counters from before it come late.
#[test]
fn what_comes_after_an_own_message_counts_from_there() {
    let told = |last_read, unread_count| ReadState {
        channel_id: c(1),
        last_read_message_id: last_read,
        unread_count,
        mention_count: 0,
    };
    let chat = |t: &mut ReadTracker, id, user| {
        t.message(&message(id, 1, user, json!({})), Some(me()), false);
        row(t, 1).unread
    };
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 0, 10, 10)]);
    t.set_panes(panes(Some(1), false));
    found(&mut t, 1, &[10, 11, 12, 13], &[11]);
    t.read_state(&told(8, 2));
    assert_eq!(
        [(11, 1), (12, 2), (13, 2)].map(|(id, u)| chat(&mut t, id, u)),
        [2; 3]
    );

    // The number does not go down as the messages it may count come in.
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 0, 4, 4)]);
    t.set_panes(panes(Some(1), false));
    found(&mut t, 1, &[5, 6, 7], &[]);
    t.read_state(&told(3, 1));
    assert_eq!([5, 6, 7].map(|id| chat(&mut t, id, 2)), [3; 3]);
}

/// Edge case: a total of mentions, or a read that misses a message, comes
/// before counters that are older than what an earlier read found.
#[test]
fn a_total_of_mentions_or_a_later_read_does_not_hide_what_a_read_found() {
    let old = ReadState {
        channel_id: c(1),
        last_read_message_id: 4,
        unread_count: 0,
        mention_count: 0,
    };
    for reads in [false, true] {
        let mut t = ReadTracker::new();
        t.ready(&[channel(1, 1, 0, 3, 4)]);
        t.set_panes(panes(Some(1), false));
        if reads {
            found(&mut t, 1, &[4, 5, 6], &[]);
            t.missing(c(1), mid(6).unwrap());
            found(&mut t, 1, &[4, 5], &[]);
        } else {
            found(&mut t, 1, &[4, 5], &[]);
            t.mention_count(c(1), 1);
        }
        assert_eq!(row(&t, 1).unread, 2);
        t.read_state(&old);
        t.message(&message(5, 1, 2, json!({})), Some(me()), false);
        assert_eq!((row(&t, 1).unread, row(&t, 1).last_message), (1, mid(5)));
    }
}

/// Edge case: the newest message the counters know is deleted, a read finds
/// a mention that no frame tells of, and the server says its total.
#[test]
fn a_mention_that_only_a_read_shows_counts_once() {
    let told = |unread_count| ReadState {
        channel_id: c(1),
        last_read_message_id: 3,
        unread_count,
        mention_count: 0,
    };
    let counts = |t: &ReadTracker| (row(t, 1).unread, row(t, 1).mentions);
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 1, 0, 3, 4)]);
    t.gone(c(1), mid(4).unwrap());
    t.read_state(&told(0));
    found(&mut t, 1, &[3, 5], &[]);
    t.mention_count(c(1), 1);
    assert_eq!(counts(&t), (1, 1));

    // Counters without a mention do not count the one that is replayed.
    let mut t = ReadTracker::new();
    t.ready(&[channel(1, 0, 0, 4, 4)]);
    found(&mut t, 1, &[4, 5], &[]);
    t.read_state(&told(1));
    let replayed = message(5, 1, 2, json!({"mentions": [1]}));
    t.message(&replayed, Some(me()), true);
    assert_eq!(counts(&t), (1, 1));
}
