//! Tests of the outbox.

use super::*;
use crate::rows::RowState;
use owncord_proto::UserId;
use owncord_proto::payloads::{Attachment, MAX_MESSAGE_CHARS, MessageSticker};

const NOW_MS: u64 = 1_800_000_000_000;

fn ch() -> ChannelId {
    ChannelId::new(5).unwrap()
}

fn req(n: u8) -> RequestId {
    RequestId::from_random_bytes([n; 16])
}

#[test]
fn ack_then_message_and_message_then_ack_are_idempotent() {
    let t = Instant::now();
    let mut o = Outbox::new();
    let a = o.enqueue(ch(), "hi", NOW_MS, [1; 16]).unwrap();
    o.frame_for(a, req(1), t).unwrap();
    let m = MessageId::new(10).unwrap();
    assert!(matches!(
        o.acknowledge(Some(a), Some(req(1)), m),
        Ack::Reconciled { .. }
    ));
    assert_eq!(o.acknowledge(Some(a), None, m), Ack::AlreadyAcked);
    assert_eq!(o.acknowledge(None, Some(req(1)), m), Ack::AlreadyAcked);
    assert!(o.is_empty());

    let b = o.enqueue(ch(), "yo", NOW_MS, [2; 16]).unwrap();
    o.frame_for(b, req(2), t).unwrap();
    let m2 = MessageId::new(11).unwrap();
    assert!(matches!(
        o.acknowledge(Some(b), None, m2),
        Ack::Reconciled { .. }
    ));
    assert_eq!(o.acknowledge(Some(b), Some(req(2)), m2), Ack::AlreadyAcked);
}

#[test]
fn a_sticker_goes_out_by_its_id_and_is_not_kept_for_the_next_run() {
    struct Kept(std::sync::Mutex<Vec<StoredSend>>);
    impl UnsentSink for Kept {
        fn save(&self, sends: Vec<StoredSend>) {
            *self.0.lock().unwrap() = sends;
        }
    }
    let sink = Arc::new(Kept(std::sync::Mutex::default()));
    let mut o = Outbox::new();
    o.restore(Unsent {
        seed: Vec::new(),
        sink: Arc::clone(&sink) as _,
    });
    let wave = MessageSticker {
        id: Some(3),
        name: "Wave".into(),
    };
    let id = o
        .enqueue_sticker(ch(), wave.clone(), None, NOW_MS, [1; 16])
        .unwrap();
    o.enqueue(ch(), "hi", NOW_MS, [2; 16]).unwrap();
    assert_eq!(sink.0.lock().unwrap().len(), 1, "only the text is kept");

    let me = UserId::new(1).unwrap();
    let row = o.echo_row(id, me, &"alice".into()).unwrap();
    assert_eq!(row.sticker.as_ref(), Some(&wave));
    assert_eq!(&*row.content, "[Sticker: Wave]");

    let frame = o.frame_for(id, req(1), Instant::now()).unwrap();
    assert_eq!(frame.sticker_id, Some(3));
    assert!(frame.content.is_empty());
    assert_eq!(frame.client_message_id, Some(id));

    let gone = MessageSticker { id: None, ..wave };
    assert_eq!(
        o.enqueue_sticker(ch(), gone, None, NOW_MS, [3; 16]),
        Err(OutboxError::Empty)
    );
}

#[test]
fn written_entries_are_resent_once_a_connection_with_the_same_id() {
    let t = Instant::now();
    let mut o = Outbox::new();
    let a = o.enqueue(ch(), "hi", NOW_MS, [1; 16]).unwrap();
    let b = o.enqueue(ch(), "never written", NOW_MS, [2; 16]).unwrap();
    let first = o.frame_for(a, req(1), t).unwrap();
    assert!(
        o.after_auth_ok(NOW_MS).is_empty(),
        "both still show as sending"
    );
    assert_eq!(due(&o, t), Some((t, a)));
    let again = o.frame_for(a, req(3), t).unwrap();
    assert_eq!(first.client_message_id, again.client_message_id);
    // Cut before `b` was written: it is still owed.
    assert_eq!(due(&o, t), Some((t, b)));
    o.frame_for(b, req(4), t).unwrap();
    assert_eq!(due(&o, t), None);
    for n in 1..MAX_RESENDS {
        o.after_auth_ok(NOW_MS);
        assert_eq!(due(&o, t).map(|d| d.1), Some(a), "drop {n}");
        o.frame_for(a, req(5), t).unwrap();
        o.frame_for(b, req(6), t).unwrap();
    }
    // `a` has used its re-sends; `b` has one left.
    o.after_auth_ok(NOW_MS);
    assert_eq!(due(&o, t).map(|d| d.1), Some(b));
    o.frame_for(b, req(7), t).unwrap();
    o.after_auth_ok(NOW_MS);
    assert_eq!(due(&o, t), None);
}

fn due(o: &Outbox, now: Instant) -> Option<(Instant, ClientMessageId)> {
    o.next_due(now, |_| Duration::ZERO)
}

/// Writes everything whose turn comes, and returns when each went out.
fn drain(
    o: &mut Outbox,
    from: Instant,
    slow: impl Fn(ChannelId) -> Duration,
) -> Vec<(Duration, ClientMessageId)> {
    let mut now = from;
    let mut out = Vec::new();
    while let Some((at, id)) = o.next_due(now, &slow) {
        now = at;
        o.frame_for(id, req(9), now).unwrap();
        out.push((now - from, id));
    }
    out
}

#[test]
fn a_full_queue_stays_inside_the_rate_limit_and_in_order() {
    let t = Instant::now();
    let mut o = Outbox::new();
    let ids: Vec<_> = (0..MAX_OUTBOX_ENTRIES)
        .map(|i| {
            let b = u8::try_from(i).unwrap();
            o.enqueue(ch(), "m", NOW_MS, [b; 16]).unwrap()
        })
        .collect();
    o.after_auth_ok(NOW_MS);
    let sent = drain(&mut o, t, |_| Duration::ZERO);
    assert_eq!(sent.iter().map(|s| s.1).collect::<Vec<_>>(), ids);
    for w in sent.windows(SEND_BURST + 1) {
        assert!(w[SEND_BURST].0 - w[0].0 >= SEND_WINDOW, "{w:?}");
    }
    // Waiting for a turn is not waiting for an answer.
    assert_eq!(sent.last().unwrap().0, Duration::from_secs(12));
}

#[test]
fn queued_messages_wait_out_slow_mode_per_channel() {
    let t = Instant::now();
    let other = ChannelId::new(6).unwrap();
    let slow = |secs| move |c: ChannelId| Duration::from_secs(if c == ch() { secs } else { 0 });
    let mut o = Outbox::new();
    let a = o.enqueue(ch(), "a", NOW_MS, [1; 16]).unwrap();
    let b = o.enqueue(ch(), "b", NOW_MS, [2; 16]).unwrap();
    let c = o.enqueue(other, "c", NOW_MS, [3; 16]).unwrap();
    o.after_auth_ok(NOW_MS);
    let sent = drain(&mut o, t, slow(10));
    let ms = Duration::from_millis;
    assert_eq!(sent, [(ms(0), a), (ms(0), c), (ms(10_500), b)]);
    assert!(
        o.expire(t + ms(16_000), NOW_MS, MAX_RETRY_WINDOW) == [a, c],
        "b's acknowledgement time starts when it is written"
    );
    for (n, id) in [a, b, c].into_iter().enumerate() {
        let m = MessageId::new(i64::try_from(n).unwrap() + 1).unwrap();
        o.acknowledge(Some(id), None, m);
    }
    // Sent while connected, or under a long slow mode: the server
    // answers.
    let live = o.enqueue(ch(), "live", NOW_MS, [4; 16]).unwrap();
    o.owe(live, Some(req(7)));
    assert_eq!(o.take_request(live), Some(req(7)));
    let now = t + ms(11_000);
    assert_eq!(o.next_due(now, slow(10)), Some((now, live)));
    o.after_auth_ok(NOW_MS);
    assert_eq!(
        o.next_due(now, slow(10)),
        Some((t + ms(21_000), live)),
        "cut before it was written: now it is a queued one"
    );
    assert_eq!(o.next_due(now, slow(300)), Some((now, live)));
    // Written, then cut without an answer: it does not wait for itself.
    o.frame_for(live, req(8), now).unwrap();
    o.after_auth_ok(NOW_MS);
    assert_eq!(o.next_due(now, slow(10)), Some((now, live)));
}

#[test]
fn a_timed_out_message_shows_as_sending_again() {
    let t = Instant::now();
    let mut o = Outbox::new();
    let a = o.enqueue(ch(), "a", NOW_MS, [1; 16]).unwrap();
    o.frame_for(a, req(1), t).unwrap();
    o.expire(t + ACK_TIMEOUT, NOW_MS, MAX_RETRY_WINDOW);
    assert_eq!(o.after_auth_ok(NOW_MS), vec![a]);
    assert!(
        o.expire(t + ACK_TIMEOUT * 3, NOW_MS, MAX_RETRY_WINDOW)
            .is_empty(),
        "no answer is awaited before it is written"
    );
}

#[test]
fn timeout_refusal_retry_and_expiry() {
    let t = Instant::now();
    let mut o = Outbox::new();
    let a = o.enqueue(ch(), "hi", NOW_MS, [1; 16]).unwrap();
    o.frame_for(a, req(1), t).unwrap();
    assert!(
        o.expire(t + Duration::from_secs(14), NOW_MS, MAX_RETRY_WINDOW)
            .is_empty()
    );
    assert_eq!(o.expire(t + ACK_TIMEOUT, NOW_MS, MAX_RETRY_WINDOW), vec![a]);
    // A failed entry is still reconcilable by a late ack.
    let m = MessageId::new(3).unwrap();
    assert!(matches!(
        o.acknowledge(None, Some(req(1)), m),
        Ack::Reconciled { .. }
    ));

    let b = o.enqueue(ch(), "x", NOW_MS, [2; 16]).unwrap();
    o.frame_for(b, req(2), t).unwrap();
    assert_eq!(o.retry(b), Err(OutboxError::InFlight));
    assert_eq!(o.refuse(req(2), Some(WsErrorCode::SlowMode)), Some(b));
    assert_eq!(o.retry(b), Ok(()));
    let day_later = NOW_MS + 25 * 3600 * 1000;
    assert_eq!(o.expire(t, day_later, MAX_RETRY_WINDOW), vec![b]);
    assert_eq!(o.retry(b), Err(OutboxError::Expired));
    o.after_auth_ok(NOW_MS);
    assert_eq!(due(&o, t), None, "expired ids are never sent");
    assert!(o.discard(b));
}

#[test]
fn limits() {
    let mut o = Outbox::new();
    assert_eq!(
        o.enqueue(ch(), "  ", NOW_MS, [0; 16]),
        Err(OutboxError::Empty)
    );
    let long = "x".repeat(MAX_MESSAGE_CHARS + 1);
    assert_eq!(
        o.enqueue(ch(), &long, NOW_MS, [0; 16]),
        Err(OutboxError::TooLong)
    );
    for i in 0..MAX_OUTBOX_ENTRIES {
        let b = u8::try_from(i).unwrap();
        o.enqueue(ch(), "m", NOW_MS, [b; 16]).unwrap();
    }
    assert_eq!(
        o.enqueue(ch(), "m", NOW_MS, [200; 16]),
        Err(OutboxError::Full)
    );
    let mut big = Outbox::new();
    let chunk = "y".repeat(MAX_MESSAGE_CHARS);
    let mut n = 0_u8;
    while big.enqueue(ch(), &chunk, NOW_MS, [n; 16]).is_ok() {
        n += 1;
    }
    assert!(big.bytes() <= MAX_OUTBOX_BYTES);
}

#[test]
fn echo_rows_never_leak_text_through_debug() {
    let mut o = Outbox::new();
    let a = o.enqueue(ch(), "sentinel-outbox", NOW_MS, [1; 16]).unwrap();
    let me = UserId::new(1).unwrap();
    let row = o.echo_row(a, me, &Arc::from("me")).unwrap();
    assert_eq!(row.state, RowState::Pending);
    assert!(!format!("{row:?}").contains("sentinel-outbox"));
    assert!(!format!("{o:?}").contains("sentinel-outbox"));
}

fn file(id: &str) -> Attachment {
    Attachment {
        id: id.into(),
        filename: "a.png".into(),
        size: 3,
        mime_type: Some("image/png".into()),
        url: None,
        width: Some(4),
        height: Some(5),
        duration_ms: None,
        waveform: None,
    }
}

#[test]
fn a_message_with_files_is_held_until_its_uploads_are_done() {
    let t = Instant::now();
    let me = UserId::new(1).unwrap();
    let name: Arc<str> = Arc::from("me");
    let mut o = Outbox::new();
    assert_eq!(
        o.enqueue_held(ch(), "", None, Arc::default(), NOW_MS, [1; 16]),
        Err(OutboxError::Empty)
    );
    let a = o
        .enqueue_held(ch(), "", None, [file("")].into(), NOW_MS, [1; 16])
        .unwrap();
    assert_eq!(o.echo_row(a, me, &name).unwrap().attachments.len(), 1);
    assert!(o.frame_for(a, req(1), t).is_none());
    assert!(o.after_auth_ok(NOW_MS).is_empty());
    o.owe(a, None);
    assert_eq!(due(&o, t), None);

    assert!(o.set_held(a, Some(FailReason::UploadFailed)));
    assert_eq!(o.retry(a), Err(OutboxError::NotUploaded));
    assert!(!o.release(a, [file("u1")].into(), NOW_MS + 10));
    assert!(o.set_held(a, None));
    assert!(o.release(a, [file("u1")].into(), NOW_MS + 10));
    let f = o.frame_for(a, req(1), t).unwrap();
    assert_eq!(f.attachments, ["u1"]);
    let row = o.echo_row(a, me, &name).unwrap();
    assert_eq!(row.attachments[0].width, None, "a card until it is stored");
    let Ack::Reconciled { files, .. } = o.acknowledge(Some(a), None, MessageId::new(9).unwrap())
    else {
        panic!("not reconciled");
    };
    assert_eq!(files[0], file("u1"));
}

#[test]
fn a_message_whose_uploads_end_late_waits_for_the_slow_mode() {
    let t = Instant::now();
    let gap = Duration::from_secs(30);
    let mut o = Outbox::new();
    let a = o
        .enqueue_held(ch(), "x", None, [file("")].into(), NOW_MS, [1; 16])
        .unwrap();
    let b = o.enqueue(ch(), "sent meanwhile", NOW_MS, [2; 16]).unwrap();
    o.owe(b, None);
    assert_eq!(o.next_due(t, |_| gap), Some((t, b)));
    o.frame_for(b, req(1), t).unwrap();
    assert!(o.release(a, [file("u1")].into(), NOW_MS + 10));
    o.owe(a, None);
    let at = t + gap + SLOW_MODE_MARGIN;
    assert_eq!(o.next_due(t, |_| gap), Some((at, a)));
    assert_eq!(due(&o, t), Some((t, a)));
}

#[test]
fn a_message_is_not_sent_again_once_its_uploads_may_be_gone() {
    let t = Instant::now();
    let mut o = Outbox::new();
    let a = o
        .enqueue_held(ch(), "x", None, [file("")].into(), NOW_MS, [1; 16])
        .unwrap();
    o.release(a, [file("u1")].into(), NOW_MS + 10);
    o.frame_for(a, req(1), t).unwrap();
    o.note_sent(a);
    assert!(o.after_auth_ok(NOW_MS + 10).is_empty());
    assert!(o.hold_lapsed(NOW_MS + 10).is_empty());
    assert_eq!(o.expire(t, NOW_MS + 10, MAX_RETRY_WINDOW), vec![a]);
    assert_eq!(o.retry(a), Err(OutboxError::Expired));
}

#[test]
fn a_message_never_sent_is_held_again_when_its_uploads_lapse() {
    let t = Instant::now();
    let mut o = Outbox::new();
    let hold = |o: &mut Outbox, r| {
        o.enqueue_held(ch(), "x", None, [file("")].into(), NOW_MS, [r; 16])
            .unwrap()
    };
    let (a, b) = (hold(&mut o, 1), hold(&mut o, 2));
    for id in [a, b] {
        assert!(o.release(id, [file("u1")].into(), NOW_MS + 10));
    }
    // The writer queue was full: a frame was built and went nowhere.
    o.frame_for(b, req(1), t).unwrap();
    assert_eq!(o.expire(t + ACK_TIMEOUT, NOW_MS, MAX_RETRY_WINDOW), [b]);
    assert!(o.hold_lapsed(NOW_MS + 9).is_empty());
    assert!(o.expire(t, NOW_MS + 10, MAX_RETRY_WINDOW).is_empty());
    assert_eq!(o.hold_lapsed(NOW_MS + 10), [a, b]);
    assert!(o.after_auth_ok(NOW_MS + 10).is_empty());
    for id in [a, b] {
        assert!(o.release(id, [file("u2")].into(), NOW_MS + 99));
    }
    assert!(o.after_auth_ok(NOW_MS + 11).is_empty());
    assert_eq!(due(&o, t), Some((t, a)));
    assert_eq!(o.frame_for(b, req(2), t).unwrap().attachments, ["u2"]);
}

#[test]
fn a_reply_carries_its_parent_in_the_frame_and_the_echo() {
    let t = Instant::now();
    let me = UserId::new(1).unwrap();
    let name: Arc<str> = Arc::from("me");
    let parent = MessageId::new(40).unwrap();
    let mut o = Outbox::new();
    let to = ReplyTo {
        id: parent,
        ping: true,
    };
    let a = o
        .enqueue_reply(ch(), "yes", Some(to), NOW_MS, [3; 16])
        .unwrap();
    let f = o.frame_for(a, req(3), t).unwrap();
    assert_eq!(f.reply_to, Some(parent));
    assert!(f.reply_ping);
    let echo = o.echo_row(a, me, &name).unwrap();
    assert_eq!(echo.reply.as_ref().map(|r| r.id), Some(parent));

    let b = o.enqueue(ch(), "plain", NOW_MS, [4; 16]).unwrap();
    let f = o.frame_for(b, req(4), t).unwrap();
    assert_eq!(f.reply_to, None);
    assert!(!f.reply_ping);
    assert!(o.echo_row(b, me, &name).unwrap().reply.is_none());
}

/// The original was deleted before the reply arrived: Retry sends the
/// text alone. Another refusal keeps the reply.
#[test]
fn a_reply_refused_for_its_original_is_retried_as_a_plain_message() {
    let t = Instant::now();
    let mut o = Outbox::new();
    let to = ReplyTo {
        id: MessageId::new(40).unwrap(),
        ping: true,
    };
    let a = o
        .enqueue_reply(ch(), "yes", Some(to), NOW_MS, [3; 16])
        .unwrap();
    o.frame_for(a, req(1), t).unwrap();
    o.refuse(req(1), Some(WsErrorCode::SlowMode));
    o.retry(a).unwrap();
    assert!(o.frame_for(a, req(2), t).unwrap().reply_to.is_some());
    o.refuse(req(2), Some(WsErrorCode::BadRequest));
    o.retry(a).unwrap();
    let f = o.frame_for(a, req(3), t).unwrap();
    assert_eq!((f.reply_to, f.content.as_str()), (None, "yes"));
}

/// An unsent message shows when it was written, on the server's clock.
#[test]
fn an_echo_has_a_time() {
    let mut o = Outbox::new();
    let a = o.enqueue(ch(), "hi", NOW_MS, [1; 16]).unwrap();
    let echo = o.echo_row(a, UserId::new(1).unwrap(), &"me".into());
    assert_eq!(&*echo.unwrap().timestamp, "2027-01-15T08:00:00Z");
}

#[derive(Default)]
struct Kept(std::sync::Mutex<Vec<Vec<StoredSend>>>);

impl UnsentSink for Kept {
    fn save(&self, sends: Vec<StoredSend>) {
        self.0.lock().unwrap().push(sends);
    }
}

#[test]
fn what_the_last_run_left_waits_for_the_user_and_changes_are_kept() {
    let kept = Arc::new(Kept::default());
    let left = |n: u8, text: &str| StoredSend {
        id: ClientMessageId::new(1_800_000_000_000, [n; 16]).unwrap(),
        channel: ChannelId::new(5).unwrap(),
        content: Arc::from(text),
        reply: None,
    };
    let mut o = Outbox::new();
    o.restore(Unsent {
        seed: vec![left(1, "a"), left(1, "twice"), left(2, " "), left(3, "b")],
        sink: kept.clone(),
    });
    assert_eq!(o.len(), 2, "a repeated id and an empty text are left out");
    assert!(o.after_auth_ok(NOW_MS).is_empty(), "never sent by itself");
    let t = Instant::now();
    assert_eq!(due(&o, t), None);
    assert!(o.unwritten().is_empty());
    assert!(kept.0.lock().unwrap().is_empty());

    o.retry(left(1, "").id).unwrap();
    o.after_auth_ok(NOW_MS);
    assert_eq!(due(&o, t), Some((t, left(1, "").id)));
    assert!(o.discard(left(3, "").id));
    let new = o
        .enqueue(ChannelId::new(5).unwrap(), "c", 1_800_000_000_001, [9; 16])
        .unwrap();
    o.acknowledge(Some(left(1, "").id), None, MessageId::new(70).unwrap());
    let kept = kept.0.lock().unwrap();
    let ids: Vec<Vec<_>> = kept
        .iter()
        .map(|k| k.iter().map(|s| s.id).collect())
        .collect();
    assert_eq!(
        ids,
        [vec![left(1, "").id], vec![left(1, "").id, new], vec![new]]
    );
    assert!(!format!("{:?}", kept[2]).contains("\"c\""));
}

#[test]
fn a_message_with_files_is_not_kept_without_them() {
    let kept = Arc::new(Kept::default());
    let mut o = Outbox::new();
    o.restore(Unsent {
        seed: Vec::new(),
        sink: kept.clone(),
    });
    let a = o
        .enqueue_held(ch(), "look", None, [file("")].into(), NOW_MS, [1; 16])
        .unwrap();
    let b = o.enqueue(ch(), "plain", NOW_MS, [2; 16]).unwrap();
    assert!(o.release(a, [file("u1")].into(), NOW_MS + 10));
    o.discard(b);
    let ids: Vec<Vec<_>> = kept
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|k| k.iter().map(|s| s.id).collect())
        .collect();
    assert_eq!(ids, [vec![], vec![b], vec![]]);
}
