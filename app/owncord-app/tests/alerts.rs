//! Live alerts to notices (design note `docs/architecture-notes/platform.md`
//! section 5): what the pump's drain hands the notifier, with a recording
//! notifier and the sample session of the view-model fixtures.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Entity, TestAppContext};
use owncord_app::alerts::{self, drain_at, poll_at, timer_armed, tracked_sessions};
use owncord_client::AlertQueue;
use owncord_client::platform::{Notice, NoticeTag, Notifier};
use owncord_client::types::{
    AlertSink as _, ChannelId, DeltaGroup, DeltaKind, LiveAlert, MemberRow, PresenceRow, Rev,
    SessionId, UserId, UserStatus,
};
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

#[derive(Default)]
struct Recorder(Mutex<Vec<Notice>>);

impl Recorder {
    fn notices(&self) -> Vec<Notice> {
        self.0.lock().unwrap().clone()
    }
}

impl Notifier for Recorder {
    fn show(&self, notice: Notice) {
        self.0.lock().unwrap().push(notice);
    }
    fn withdraw(&self, _tag: &NoticeTag) {}
}

fn session(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}

fn channel(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

/// `general` is 1, `games` 2 in the sample; the reader is `owl` (user 1).
const GENERAL: i64 = 1;
const GAMES: i64 = 2;
const FOX: i64 = 2;

struct Rig {
    models: Entity<ViewModels>,
    queue: Arc<AlertQueue>,
    recorder: Arc<Recorder>,
    t0: Instant,
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let recorder = Arc::new(Recorder::default());
    let sink = Arc::clone(&recorder);
    let models = cx.update(|cx| {
        alerts::install(sink, cx);
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(1), 5, cx);
        m.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| {
                s.set_user(session(1), UserId::new(1).unwrap());
            });
        });
        m
    });
    cx.run_until_parked();
    Rig {
        models,
        queue: Arc::new(AlertQueue::new(|| {})),
        recorder,
        t0: Instant::now(),
    }
}

fn chat(channel: i64, id: i64, author: i64) -> LiveAlert {
    let msg = serde_json::from_value(serde_json::json!({
        "id": id,
        "channel_id": channel,
        "user": {"id": author, "username": "fox_u"},
        "content": "anyone up?",
        "timestamp": "2026-12-16T18:00:00Z",
    }))
    .unwrap();
    LiveAlert::Message(Arc::new(msg))
}

fn rise(channel: i64) -> LiveAlert {
    LiveAlert::MentionCount {
        channel: self::channel(channel),
        previous: 0,
        count: 1,
    }
}

impl Rig {
    fn offer(&self, s: u64, alert: LiveAlert, cx: &mut TestAppContext) {
        self.queue.offer(session(s), alert);
        cx.update(|cx| drain_at(&self.queue, &self.models, self.t0, cx));
    }

    fn look_at(&self, focused: bool, at_bottom: bool, cx: &mut TestAppContext) {
        cx.update(|cx| {
            self.models.update(cx, |m, cx| {
                m.navigator.update(cx, |n, _| {
                    n.open_channel(session(1), channel(GENERAL));
                    n.set_window_focused(focused);
                    n.set_main_at_bottom(at_bottom);
                });
            });
        });
    }

    fn end(&self, s: u64, cx: &mut TestAppContext) {
        cx.update(|cx| {
            self.models.update(cx, |m, cx| {
                m.servers.update(cx, |l, _| l.session_ended(session(s)));
            });
        });
    }
}

/// Edge case: the reader is looking at the channel.
#[gpui::test]
fn a_message_in_the_channel_being_read_does_not_notify(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(true, true, cx);
    rig.offer(1, chat(GENERAL, 6, FOX), cx);
    assert!(rig.recorder.notices().is_empty());

    // Focused on another channel: the popup is left to the chime.
    rig.offer(1, chat(GAMES, 7, FOX), cx);
    assert!(rig.recorder.notices().is_empty());

    // Scrolled back into history, the newest messages are not in view.
    rig.look_at(true, false, cx);
    rig.offer(1, chat(GENERAL, 8, FOX), cx);
    assert_eq!(rig.recorder.notices().len(), 1);
}

#[gpui::test]
fn a_message_elsewhere_while_unfocused_notifies_once(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    rig.offer(1, chat(GAMES, 9, FOX), cx);
    let notices = rig.recorder.notices();
    assert_eq!(notices.len(), 1);
    let n = &notices[0];
    assert_eq!(n.title, "fox in #games");
    assert_eq!(n.body, "anyone up?");
    assert_eq!(n.target.session, session(1));
    assert_eq!(n.target.channel, channel(GAMES));
    assert_eq!(n.target.message.map(|m| m.get()), Some(9));
    assert_eq!(&*n.target.server, "chat.example:8443");
}

#[gpui::test]
fn the_readers_own_message_does_not_notify(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.offer(1, chat(GAMES, 9, 1), cx);
    assert!(rig.recorder.notices().is_empty());
}

#[gpui::test]
fn a_message_on_another_signed_in_server_is_titled_with_the_channel_fallback(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    cx.update(|cx| {
        rig.models.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| {
                s.signed_in("other.example", "Other", session(2));
                s.set_user(session(2), UserId::new(1).unwrap());
            });
        });
    });
    // Channel 2 is `games` in the live session's tree, not in this one's.
    rig.offer(2, chat(GAMES, 40, FOX), cx);
    let notices = rig.recorder.notices();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].title, "fox_u in #Channel 2 \u{b7} Other");
    assert_eq!(notices[0].target.session, session(2));
    assert_eq!(&*notices[0].target.server, "other.example");
}

/// A mention rise waits for its grace, then alerts.
#[gpui::test]
fn a_pending_mention_rise_alerts_when_it_comes_due(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    rig.offer(1, rise(GAMES), cx);
    assert!(rig.recorder.notices().is_empty());
    assert_eq!(tracked_sessions_of(cx), 1);
    assert!(cx.update(|cx| timer_armed(cx)));
    cx.update(|cx| poll_at(&rig.models, rig.t0 + Duration::from_secs(4), cx));
    let notices = rig.recorder.notices();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].title, "You were mentioned in #games");
    assert!(!cx.update(|cx| timer_armed(cx)), "nothing left to wait for");
}

/// Edge case: the session ends while a mention rise is pending.
#[gpui::test]
fn a_session_that_ends_with_a_pending_rise_never_alerts(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    rig.offer(1, rise(GAMES), cx);
    assert_eq!(tracked_sessions_of(cx), 1);
    assert!(cx.update(|cx| timer_armed(cx)));

    rig.end(1, cx);
    // The timer fires before anything drained.
    cx.update(|cx| poll_at(&rig.models, rig.t0 + Duration::from_secs(4), cx));
    assert!(rig.recorder.notices().is_empty());
    assert_eq!(tracked_sessions_of(cx), 0);
    assert!(!cx.update(|cx| timer_armed(cx)));

    // A late input from the ended session is dropped too.
    rig.offer(1, chat(GAMES, 50, FOX), cx);
    rig.offer(1, rise(GAMES), cx);
    cx.update(|cx| poll_at(&rig.models, rig.t0 + Duration::from_secs(8), cx));
    assert!(rig.recorder.notices().is_empty());
    assert_eq!(tracked_sessions_of(cx), 0);
}

/// A rise polled a moment before it is due (a timer that woke early) stays
/// pending, keeps a timer armed and alerts at the next poll.
#[gpui::test]
fn a_rise_polled_early_alerts_at_the_next_poll(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    rig.offer(1, rise(GAMES), cx);
    cx.update(|cx| poll_at(&rig.models, rig.t0 + Duration::from_secs(1), cx));
    assert!(rig.recorder.notices().is_empty());
    assert!(cx.update(|cx| timer_armed(cx)));
    cx.update(|cx| poll_at(&rig.models, rig.t0 + Duration::from_secs(4), cx));
    assert_eq!(rig.recorder.notices().len(), 1);
}

/// The member list follows another session's member delta while the tree
/// stays: its names are not used for this session.
#[gpui::test]
fn another_sessions_member_list_is_not_asked(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    let other = DeltaGroup::new(
        session(2),
        Rev(1),
        vec![DeltaKind::MembersSnapshot {
            members: vec![(
                Arc::new(MemberRow::new(UserId::new(FOX).unwrap(), "wolf")),
                Arc::new(PresenceRow::new(UserStatus::Online)),
            )]
            .into(),
        }],
    );
    cx.update(|cx| {
        rig.models.update(cx, |m, cx| {
            m.apply_group(other, cx);
        });
    });
    rig.offer(1, chat(GAMES, 9, FOX), cx);
    let notices = rig.recorder.notices();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].title, "fox_u in #games");
}

fn tracked_sessions_of(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| tracked_sessions(cx))
}
