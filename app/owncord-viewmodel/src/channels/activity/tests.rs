//! Tests of `activity`.

use owncord_client::types::Rev;

use super::*;

fn delta(session: u64, kind: DeltaKind) -> Delta {
    Delta {
        session_id: SessionId::new(session).unwrap(),
        rev: Rev::default(),
        kind,
    }
}

fn totals(a: &Activity, session: SessionId) -> (bool, u32) {
    let c = a.counts(session, |_| Quiet::default());
    (c.unread, c.mentions)
}

fn row(unread: u32, mentions: u32) -> UnreadRow {
    let mut r = UnreadRow::default();
    r.unread = unread;
    r.mentions = mentions;
    r
}

#[test]
fn nothing_comes_back_after_the_session_ends() {
    let s1 = SessionId::new(1).unwrap();
    let ch = ChannelId::new(1).unwrap();
    let mut a = Activity::new();
    assert!(a.apply(&delta(
        1,
        DeltaKind::UnreadChanged {
            channel: ch,
            unread: row(1, 0)
        }
    )));
    let rev = a.unread_rev();
    assert!(a.apply(&delta(1, DeltaKind::SessionEnded)));
    assert_ne!(a.unread_rev(), rev);
    // Later in the same group: dropped, not a new entry.
    assert!(!a.apply(&delta(
        1,
        DeltaKind::UnreadChanged {
            channel: ch,
            unread: row(5, 5)
        }
    )));
    assert!(!a.apply(&delta(
        1,
        DeltaKind::TypingChanged {
            channel: ch,
            users: vec![UserId::new(2).unwrap()].into()
        }
    )));
    assert_eq!(totals(&a, s1), (false, 0));
    assert!(a.typing(s1, ch).is_empty());
    // Typing never moves the unread revision.
    let rev = a.unread_rev();
    a.apply(&delta(
        2,
        DeltaKind::TypingChanged {
            channel: ch,
            users: vec![UserId::new(2).unwrap()].into(),
        },
    ));
    assert_eq!(a.unread_rev(), rev);
}

/// A channel being read moves its pointers with each message.
#[test]
fn a_read_pointer_counts_nothing() {
    let (s1, s2) = (SessionId::new(1).unwrap(), SessionId::new(2).unwrap());
    let mut a = Activity::new();
    let unread = |a: &mut Activity, count, last| {
        let mut unread = row(count, 0);
        unread.last_read = owncord_client::types::MessageId::new(last);
        let channel = ChannelId::new(1).unwrap();
        a.apply(&delta(1, DeltaKind::UnreadChanged { channel, unread }))
    };
    assert!(unread(&mut a, 1, 5));
    let (all, one, other) = (a.unread_rev(), a.counts_rev(s1), a.counts_rev(s2));
    assert!(!unread(&mut a, 1, 6), "nothing that shows");
    let kept = a.unread_row(s1, ChannelId::new(1).unwrap()).unwrap();
    assert_eq!(kept.last_read, owncord_client::types::MessageId::new(6));
    assert_eq!((a.unread_rev(), a.counts_rev(s1)), (all, one));
    assert!(unread(&mut a, 0, 7));
    assert_ne!(a.unread_rev(), all);
    assert_ne!(a.counts_rev(s1), one);
    assert_eq!(a.counts_rev(s2), other);
}

#[test]
fn counters_sum_per_session_and_end_with_it() {
    let (s1, s2) = (SessionId::new(1).unwrap(), SessionId::new(2).unwrap());
    let ch = |n| ChannelId::new(n).unwrap();
    let mut a = Activity::new();
    assert!(a.apply(&delta(
        1,
        DeltaKind::UnreadChanged {
            channel: ch(1),
            unread: row(3, 1)
        }
    )));
    assert!(a.apply(&delta(
        1,
        DeltaKind::UnreadChanged {
            channel: ch(2),
            unread: row(0, 2)
        }
    )));
    assert!(!a.apply(&delta(
        1,
        DeltaKind::UnreadChanged {
            channel: ch(2),
            unread: row(0, 2)
        }
    )));
    assert!(a.apply(&delta(
        2,
        DeltaKind::UnreadChanged {
            channel: ch(1),
            unread: row(0, 0)
        }
    )));
    assert_eq!(totals(&a, s1), (true, 3));
    assert_eq!(totals(&a, s2), (false, 0));
    assert_eq!(a.unread(s1, ch(1)), (3, 1));

    let users: Arc<[UserId]> = Arc::from([UserId::new(9).unwrap()]);
    assert!(a.apply(&delta(
        1,
        DeltaKind::TypingChanged {
            channel: ch(1),
            users
        }
    )));
    assert_eq!(a.typing(s1, ch(1)).len(), 1);
    assert!(a.apply(&delta(
        1,
        DeltaKind::TypingChanged {
            channel: ch(1),
            users: Arc::from([])
        }
    )));
    assert!(a.typing(s1, ch(1)).is_empty());

    assert!(a.apply(&delta(1, DeltaKind::SessionEnded)));
    assert_eq!(totals(&a, s1), (false, 0));
    assert_eq!(totals(&a, s2), (false, 0));
}

#[test]
fn dm_counters_count_toward_the_direct_button_not_the_server_tab() {
    let s1 = SessionId::new(1).unwrap();
    let channel = ChannelId::new(1).unwrap();
    let dm = ChannelId::new(40).unwrap();
    let mut a = Activity::new();
    for (c, r) in [(channel, row(0, 0)), (dm, row(2, 1))] {
        a.apply(&delta(
            1,
            DeltaKind::UnreadChanged {
                channel: c,
                unread: r,
            },
        ));
    }
    // Before the DM list arrives the DM still looks like a channel.
    assert_eq!(totals(&a, s1), (true, 1));
    let dm_row = owncord_client::types::DmRow {
        id: dm,
        name: "".into(),
        is_group: false,
        peers: Arc::from([]),
        owner: None,
        icon: "".into(),
        last_message: None,
        last_author: None,
        preview: owncord_client::types::rich_of(""),
        last_at: "".into(),
    };
    let rev = a.unread_rev();
    assert!(a.apply(&delta(
        1,
        DeltaKind::DmsChanged {
            dms: vec![Arc::new(dm_row.clone())].into()
        }
    )));
    assert_ne!(a.unread_rev(), rev);
    assert_eq!(totals(&a, s1), (false, 0));
    let dms = |a: &Activity, muted| {
        let c = a.counts(s1, |_| Quiet {
            muted,
            nothing: true,
            voice: false,
        });
        (c.dm_unread, c.dm_mentions, c.direct)
    };
    assert_eq!(dms(&a, false), (true, 1, 2), "a level never quiets a DM");
    assert_eq!(dms(&a, true), (true, 1, 1), "muted: its mentions only");
    // The same list again changes nothing.
    assert!(!a.apply(&delta(
        1,
        DeltaKind::DmsChanged {
            dms: vec![Arc::new(dm_row)].into()
        }
    )));
    // A closed DM leaves both totals.
    a.apply(&delta(1, DeltaKind::ChannelRemoved { channel: dm }));
    assert_eq!(dms(&a, false), (false, 0, 0));
}

/// Edge case: a followed thread is not a channel: its unread messages
/// light no dot, its mentions count by its parent's level, and those of
/// an archived one do not.
#[test]
fn a_followed_thread_adds_its_mentions_by_its_parents_level() {
    let s1 = SessionId::new(1).unwrap();
    let ch = |n| ChannelId::new(n).unwrap();
    let threads = |archived: bool| {
        let info: owncord_client::types::ThreadInfo = serde_json::from_value(serde_json::json!({
            "id": 50, "parent_id": 1, "name": "t", "starter_message_id": 9,
            "archived": archived, "locked": false, "auto_archive_minutes": 1440,
            "message_count": 0, "created_at": "2026-12-19T10:00:00Z"
        }))
        .unwrap();
        let row = owncord_client::types::ThreadRow::from_wire(&info, Some(true));
        DeltaKind::ThreadsChanged {
            threads: Arc::from(vec![Arc::new(row)]),
        }
    };
    let mut a = Activity::new();
    a.apply(&delta(1, threads(false)));
    a.apply(&delta(
        1,
        DeltaKind::UnreadChanged {
            channel: ch(50),
            unread: row(3, 2),
        },
    ));
    assert_eq!(totals(&a, s1), (false, 2));
    let nothing = |c| Quiet {
        nothing: c == ch(1),
        ..Quiet::default()
    };
    assert_eq!(a.counts(s1, nothing).mentions, 0);
    assert!(a.apply(&delta(1, threads(true))));
    assert_eq!(totals(&a, s1), (false, 0));
    a.apply(&delta(
        1,
        DeltaKind::ThreadsChanged {
            threads: Arc::from(Vec::new()),
        },
    ));
    assert_eq!(a.unread(s1, ch(50)), (0, 0));
}
