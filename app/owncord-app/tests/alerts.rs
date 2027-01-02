//! Live alerts to notices (design note `docs/architecture/platform.md`
//! section 5): what the pump's drain hands the notifier, with a recording
//! notifier and the sample session of the view-model fixtures.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

#[path = "common/recorder.rs"]
mod recorder;

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Entity, TestAppContext};
use owncord_app::alerts::{self, drain_at, poll_at, timer_armed, tracked_sessions};
use owncord_app::follow::notifications;
use owncord_client::notify::Level;
use owncord_client::platform::Notice;
use owncord_client::types::{
    AlertSink as _, ChannelId, ChannelRow, DeltaGroup, DeltaKind, HistoryEdge, LiveAlert,
    MemberRow, NotificationLevel, PresenceRow, Rev, RoleId, RoleRow, ServerPolicies, SessionId,
    ThreadInfo, ThreadRow, UserId, UserStatus, WindowKey, WsErrorCode,
};
use owncord_client::{AlertQueue, NotifyChoices, SettingValue, SettingsStore, settings::registry};
use owncord_testutil::nap;
use owncord_ui::{ToastKind, toast};
use owncord_viewmodel::{NotifyLevels, ViewModels, fixtures};
use recorder::Recorder;

fn session(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}

fn channel(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

/// The sample server's key.
const SERVER: &str = "chat.example:8443";
/// `general` is 1, `games` 2 in the sample; the reader is `owl` (user 1).
const GENERAL: i64 = 1;
const GAMES: i64 = 2;
const FOX: i64 = 2;

struct Rig {
    models: Entity<ViewModels>,
    queue: Arc<AlertQueue>,
    recorder: Arc<Recorder>,
    store: Arc<SettingsStore>,
    t0: Instant,
}

/// The global level is "All messages".
fn rig(cx: &mut TestAppContext) -> Rig {
    let store = Arc::new(SettingsStore::new());
    store
        .set(
            registry::NOTIFICATION_LEVEL,
            SettingValue::Text("all".into()),
        )
        .unwrap();
    let settings = Arc::clone(&store);
    let recorder = Arc::new(Recorder::default());
    let sink = Arc::clone(&recorder);
    let models = cx.update(|cx| {
        owncord_ui::Theme::install(owncord_ui::ThemeTokens::dark(), cx);
        alerts::install(sink, cx);
        let m = fixtures::models(cx);
        fixtures::load(&m, session(1), 5, cx);
        m.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| {
                s.set_user(session(1), UserId::new(1).unwrap());
            });
            m.notify_levels.update(cx, |l, _| {
                *l = NotifyLevels::new(Arc::new(NotifyChoices::default()), settings);
            });
        });
        m
    });
    cx.run_until_parked();
    Rig {
        models,
        queue: Arc::new(AlertQueue::new(|| {})),
        recorder,
        store,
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
    fn notices(&self) -> Vec<Notice> {
        self.recorder.notices.lock().unwrap().clone()
    }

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

    fn levels(
        &self,
        f: impl FnOnce(&mut NotifyLevels, &mut gpui::Context<NotifyLevels>),
        cx: &mut TestAppContext,
    ) {
        let levels = self.models.read_with(cx, |m, _| m.notify_levels.clone());
        levels.update(cx, f);
    }

    /// Whether a message in `channel` alerts; `id` also spaces them out.
    fn alerts(&self, channel: i64, id: i64, cx: &mut TestAppContext) -> bool {
        let before = self.notices().len();
        self.queue.offer(session(1), chat(channel, id, FOX));
        let at = self.t0 + Duration::from_secs(60) * u32::try_from(id).unwrap();
        cx.update(|cx| drain_at(&self.queue, &self.models, at, cx));
        self.notices().len() > before
    }

    fn apply(&self, s: u64, kind: DeltaKind, cx: &mut TestAppContext) {
        let group = DeltaGroup::new(session(s), Rev(9), vec![kind]);
        self.models.update(cx, |m, cx| {
            m.apply_group(group, cx);
        });
    }

    /// What lies past the newest loaded row of `channel`.
    fn newer_edge(&self, channel: i64, newer: HistoryEdge, cx: &mut TestAppContext) {
        let kind = DeltaKind::HistoryChanged {
            window: WindowKey(self::channel(channel)),
            older: HistoryEdge::More,
            newer,
        };
        self.apply(1, kind, cx);
    }

    /// The servers whose notices were taken back.
    fn taken_back(&self) -> Vec<String> {
        let servers = self.recorder.servers.lock().unwrap();
        servers.iter().map(ToString::to_string).collect()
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
    assert!(rig.notices().is_empty());

    // Focused on another channel: the popup is left to the chime.
    rig.offer(1, chat(GAMES, 7, FOX), cx);
    assert!(rig.notices().is_empty());

    // Scrolled up a little, the same conversation is still being read.
    rig.look_at(true, false, cx);
    rig.offer(1, chat(GENERAL, 8, FOX), cx);
    assert!(rig.notices().is_empty());

    // Deep in history after a jump, the newest messages are not loaded.
    rig.newer_edge(GENERAL, HistoryEdge::More, cx);
    rig.offer(1, chat(GENERAL, 9, FOX), cx);
    assert_eq!(rig.notices().len(), 1);
}

#[gpui::test]
fn a_message_elsewhere_while_unfocused_notifies_once(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    rig.offer(1, chat(GAMES, 9, FOX), cx);
    let notices = rig.notices();
    assert_eq!(notices.len(), 1);
    let n = &notices[0];
    assert_eq!(n.title, "fox in #games");
    assert_eq!(n.body, "anyone up?");
    assert_eq!(n.target.session, session(1));
    assert_eq!(n.target.channel, channel(GAMES));
    assert_eq!(n.target.message.map(|m| m.get()), Some(9));
    assert_eq!(&*n.target.server, "chat.example:8443");
}

/// A mention and a time read as in the message itself.
#[gpui::test]
fn a_popup_says_its_tokens_in_words(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    let owner = RoleRow::new(RoleId::new(1).unwrap(), "Owner", 1);
    let roles = vec![Arc::new(owner)].into();
    let group = DeltaGroup::new(session(1), Rev(50), vec![DeltaKind::RolesChanged { roles }]);
    cx.update(|cx| rig.models.update(cx, |m, cx| m.apply_group(group, cx)));
    let LiveAlert::Message(mut msg) = chat(GAMES, 9, FOX) else {
        unreachable!()
    };
    Arc::make_mut(&mut msg).content = "<@2> <@&1> <@999> <@&999> <t:0:d>".into();
    rig.offer(1, LiveAlert::Message(msg), cx);
    assert_eq!(
        rig.notices()[0].body,
        "@fox @Owner @unknown-user @deleted-role 1970-01-01"
    );
}

#[gpui::test]
fn the_readers_own_message_does_not_notify(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.offer(1, chat(GAMES, 9, 1), cx);
    assert!(rig.notices().is_empty());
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
    let notices = rig.notices();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].title, "fox_u in #Channel 2 \u{b7} Other");
    assert_eq!(notices[0].target.session, session(2));
    assert_eq!(&*notices[0].target.server, "other.example");
}

fn row(n: i64, name: &str, default: NotificationLevel) -> Arc<ChannelRow> {
    let base = fixtures::channels().first().cloned().unwrap();
    Arc::new(ChannelRow {
        id: channel(n),
        name: name.into(),
        notification_default: default,
        ..ChannelRow::clone(&base)
    })
}

/// Edge case: a server that is signed in but not on screen keeps its own
/// channel names and levels, whichever server's tree is shown.
#[gpui::test]
fn each_signed_in_server_has_its_own_names_and_levels(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.models.update(cx, |m, cx| {
        m.servers.update(cx, |s, _| {
            s.signed_in("other.example", "Other", session(2));
            s.set_user(session(2), UserId::new(1).unwrap());
        });
    });
    let channels: Arc<[Arc<ChannelRow>]> =
        vec![row(GAMES, "music", NotificationLevel::Unset)].into();
    rig.apply(2, DeltaKind::ChannelTreeChanged { channels }, cx);
    rig.offer(2, chat(GAMES, 40, FOX), cx);
    rig.offer(1, chat(GAMES, 41, FOX), cx);
    let titles: Vec<String> = rig.notices().into_iter().map(|n| n.title).collect();
    assert_eq!(titles.len(), 2);
    assert!(titles[0].contains("#music"), "{titles:?}");
    assert!(titles[1].contains("#games"), "{titles:?}");

    rig.levels(
        |l, cx| l.set_server_level("other.example", Some(Level::Nothing), cx),
        cx,
    );
    rig.offer(2, chat(GAMES, 42, FOX), cx);
    assert_eq!(rig.notices().len(), 2);
    assert!(rig.alerts(GAMES, 43, cx), "only that server is quiet");
}

/// A DM passes every level, on a server that is not on screen too, and is
/// named for the person.
#[gpui::test]
fn a_dm_alerts_at_every_level_under_its_own_name(cx: &mut TestAppContext) {
    const DM: i64 = 60;
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    rig.models.update(cx, |m, cx| {
        m.servers.update(cx, |s, _| {
            s.signed_in("other.example", "Other", session(2));
            s.set_user(session(2), UserId::new(1).unwrap());
        });
    });
    cx.update(|cx| {
        for s in [session(1), session(2)] {
            fixtures::set_dms(&rig.models, s, vec![fixtures::dm(DM, "fox", FOX, "")], cx);
        }
    });
    rig.levels(
        |l, cx| {
            l.set_server_level(SERVER, Some(Level::Nothing), cx);
            l.set_server_level("other.example", Some(Level::Nothing), cx);
        },
        cx,
    );
    assert!(!rig.alerts(GAMES, 9, cx));
    assert!(rig.alerts(DM, 10, cx));
    rig.offer(2, chat(DM, 11, FOX), cx);
    let notices = rig.notices();
    assert_eq!(notices.len(), 2);
    assert!(notices[0].title.starts_with("fox"), "{}", notices[0].title);
    assert!(
        !notices[0].title.contains("Channel"),
        "{}",
        notices[0].title
    );
}

/// A thread takes its parent's level, mute and name.
#[gpui::test]
fn a_thread_alerts_as_its_parent_does(cx: &mut TestAppContext) {
    const THREAD: i64 = 70;
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    let info: ThreadInfo = serde_json::from_value(serde_json::json!({
        "id": THREAD, "parent_id": GAMES, "name": "plan", "starter_message_id": null,
        "archived": false, "locked": false, "auto_archive_minutes": 1440,
        "message_count": 0, "created_at": "2026-12-19T10:00:00Z"
    }))
    .unwrap();
    let threads = vec![Arc::new(ThreadRow::from_wire(&info, Some(true)))].into();
    rig.apply(1, DeltaKind::ThreadsChanged { threads }, cx);
    rig.levels(
        |l, cx| {
            l.set_server_level(SERVER, Some(Level::Mentions), cx);
            l.set_channel_level(SERVER, channel(GAMES), Some(Level::All), cx);
        },
        cx,
    );
    assert!(rig.alerts(THREAD, 10, cx));
    let title = rig.notices()[0].title.clone();
    assert!(title.contains("games") && title.contains("plan"), "{title}");
    rig.levels(|l, cx| l.mute(SERVER, channel(GAMES), None, cx), cx);
    assert!(!rig.alerts(THREAD, 11, cx));
}

/// Edge case: a mute that ended while the app was closed.
#[gpui::test]
fn a_mute_that_ended_before_the_start_is_dropped(cx: &mut TestAppContext) {
    let choices = Arc::new(NotifyChoices::default());
    let short = Some(Duration::from_secs(60));
    choices.set_mute(SERVER, channel(GAMES), short, 1);
    let levels = cx.new(|_| NotifyLevels::new(Arc::clone(&choices), Arc::default()));
    let _sub = cx.update(|cx| notifications::end_mutes(&levels, cx));
    assert!(
        choices.mutes(SERVER, 1).is_empty(),
        "even for an older clock"
    );
}

/// The user's choices, then the admin's defaults, then the global level.
#[gpui::test]
fn the_nearest_level_counts_and_a_mute_is_quiet(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    assert!(rig.alerts(GAMES, 10, cx));
    rig.levels(|l, cx| l.mute(SERVER, channel(GAMES), None, cx), cx);
    assert!(!rig.alerts(GAMES, 11, cx));
    assert!(rig.alerts(GENERAL, 12, cx), "only the muted one");
    rig.levels(|l, cx| l.unmute(SERVER, channel(GAMES), cx), cx);
    assert!(rig.alerts(GAMES, 13, cx));

    let mut policies = ServerPolicies::default();
    policies.notification_default = NotificationLevel::Mentions;
    let policies = Arc::new(policies);
    rig.apply(1, DeltaKind::PoliciesChanged { policies }, cx);
    assert!(!rig.alerts(GAMES, 14, cx), "the admin made it quieter");
    let channels: Arc<[Arc<ChannelRow>]> = vec![
        row(GENERAL, "general", NotificationLevel::Unset),
        row(GAMES, "games", NotificationLevel::All),
    ]
    .into();
    rig.apply(1, DeltaKind::ChannelTreeChanged { channels }, cx);
    assert!(rig.alerts(GAMES, 15, cx), "but not this channel");
    assert!(!rig.alerts(GENERAL, 16, cx));

    let all = SettingValue::Text("mentions".into());
    rig.store.set(registry::NOTIFICATION_LEVEL, all).unwrap();
    assert!(!rig.alerts(GAMES, 17, cx), "an admin never makes it louder");
    rig.levels(
        |l, cx| l.set_channel_level(SERVER, channel(GAMES), Some(Level::All), cx),
        cx,
    );
    assert!(rig.alerts(GAMES, 18, cx), "the user does");
}

/// A choice made right after a mute ended, before its timer ran, does not
/// keep the ended mute.
#[gpui::test]
fn a_change_after_a_mute_ended_still_ends_it(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let levels = rig.models.read_with(cx, |m, _| m.notify_levels.clone());
    let _sub = cx.update(|cx| notifications::end_mutes(&levels, cx));
    let short = Some(Duration::from_millis(5));
    rig.levels(|l, cx| l.mute(SERVER, channel(GAMES), short, cx), cx);
    nap(Duration::from_millis(20));
    rig.levels(|l, cx| l.mute(SERVER, channel(GENERAL), None, cx), cx);
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    let left = levels.read_with(cx, |l, _| l.choices().mutes(SERVER, 0).len());
    assert_eq!(left, 1);
}

/// Edge case: a timed mute that nobody looks at ends by itself, and those
/// who draw it hear about it.
#[gpui::test]
fn a_timed_mute_ends_by_itself(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let levels = rig.models.read_with(cx, |m, _| m.notify_levels.clone());
    let changes = Rc::new(std::cell::Cell::new(0));
    let seen = Rc::clone(&changes);
    let _subs = cx.update(|cx| {
        [
            notifications::end_mutes(&levels, cx),
            cx.observe(&levels, move |_, _| seen.set(seen.get() + 1)),
        ]
    });
    let short = Some(Duration::from_millis(30));
    rig.levels(|l, cx| l.mute(SERVER, channel(GAMES), short, cx), cx);
    rig.levels(|l, cx| l.mute(SERVER, channel(GENERAL), None, cx), cx);
    cx.run_until_parked();
    let muted =
        |cx: &mut TestAppContext| levels.read_with(cx, |l, _| l.choices().mutes(SERVER, 0).len());
    assert_eq!((muted(cx), changes.get()), (2, 2));
    // The end is measured on the real clock, the wait on the test's.
    nap(Duration::from_millis(60));
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!((muted(cx), changes.get()), (1, 3), "one left, for good");
    assert!(levels.read_with(cx, |l, _| l.next_end()).is_none());
}

/// A mention rise waits for its grace, then alerts.
#[gpui::test]
fn a_pending_mention_rise_alerts_when_it_comes_due(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    rig.offer(1, rise(GAMES), cx);
    assert!(rig.notices().is_empty());
    assert_eq!(tracked_sessions_of(cx), 1);
    assert!(cx.update(|cx| timer_armed(cx)));
    cx.update(|cx| poll_at(&rig.models, rig.t0 + Duration::from_secs(4), cx));
    let notices = rig.notices();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].title, "You were mentioned in #games");
    assert!(!cx.update(|cx| timer_armed(cx)), "nothing left to wait for");
}

/// A notice shows who wrote and what: it does not outlive the sign-in.
#[gpui::test]
fn a_session_that_ends_takes_its_notices_back(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    rig.offer(1, chat(GAMES, 9, FOX), cx);
    assert_eq!(rig.notices().len(), 1);
    assert!(rig.taken_back().is_empty());

    rig.end(1, cx);
    for _ in 0..2 {
        cx.update(|cx| drain_at(&rig.queue, &rig.models, rig.t0, cx));
        assert_eq!(rig.taken_back(), [SERVER], "once");
    }
}

/// Edge case: the notices are from before the app was started again, so
/// nothing alerted in this run.
#[gpui::test]
fn a_session_without_an_alert_takes_back_what_an_earlier_run_left(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let drain = |rig: &Rig, cx: &mut TestAppContext| {
        cx.update(|cx| drain_at(&rig.queue, &rig.models, rig.t0, cx));
    };
    drain(&rig, cx);
    assert_eq!(tracked_sessions_of(cx), 0);
    assert!(rig.taken_back().is_empty());
    rig.end(1, cx);
    drain(&rig, cx);
    assert_eq!(rig.taken_back(), [SERVER]);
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
    assert!(rig.notices().is_empty());
    assert_eq!(tracked_sessions_of(cx), 0);
    assert!(!cx.update(|cx| timer_armed(cx)));

    // A late input from the ended session is dropped too.
    rig.offer(1, chat(GAMES, 50, FOX), cx);
    rig.offer(1, rise(GAMES), cx);
    cx.update(|cx| poll_at(&rig.models, rig.t0 + Duration::from_secs(8), cx));
    assert!(rig.notices().is_empty());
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
    assert!(rig.notices().is_empty());
    assert!(cx.update(|cx| timer_armed(cx)));
    cx.update(|cx| poll_at(&rig.models, rig.t0 + Duration::from_secs(4), cx));
    assert_eq!(rig.notices().len(), 1);
}

/// Another session's members never name someone in this one, with the same
/// user id or not.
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
    let notices = rig.notices();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].title, "fox in #games");
}

fn tracked_sessions_of(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| tracked_sessions(cx))
}

/// A chat hidden beside a call, or covered by Settings, is not being read,
/// so its channel alerts as any other; after a reconnect too, when the
/// server reports it as activity.
#[gpui::test]
fn a_chat_that_nobody_can_see_still_alerts(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(false, true, cx);
    let navigator = rig.models.read_with(cx, |m, _| m.navigator.clone());
    navigator.update(cx, |n, _| n.set_chat_hidden(true));
    rig.offer(1, chat(GENERAL, 40, FOX), cx);
    assert_eq!(rig.notices().len(), 1, "chat turned off");

    navigator.update(cx, |n, _| {
        n.set_chat_hidden(false);
        n.open_settings(owncord_viewmodel::SettingsTab::Account);
    });
    let entry = serde_json::from_value(serde_json::json!({
        "channel_id": GENERAL,
        "message_id": 90,
        "author_id": FOX,
        "mentions_you": true,
        "mentions_everyone": false,
    }))
    .unwrap();
    let activity = LiveAlert::Activity(vec![entry].into());
    rig.offer(1, activity, cx);
    assert_eq!(rig.notices().len(), 2, "covered by Settings");
}

#[gpui::test]
fn a_blocked_person_does_not_alert(cx: &mut TestAppContext) {
    let rig = rig(cx);
    cx.update(|cx| {
        fixtures::set_blocks(&rig.models, session(1), vec![UserId::new(FOX).unwrap()], cx);
    });
    assert!(!rig.alerts(GAMES, 50, cx));
    cx.update(|cx| fixtures::set_blocks(&rig.models, session(1), Vec::new(), cx));
    assert!(rig.alerts(GAMES, 51, cx));
}

#[gpui::test]
fn a_refused_custom_status_says_why(cx: &mut TestAppContext) {
    cx.update(owncord_ui::init);
    let rig = rig(cx);
    for (code, text) in [
        (
            Some(WsErrorCode::TimedOut),
            "You can't set a custom status while you are timed out.",
        ),
        (
            Some(WsErrorCode::NewMemberWait),
            "New members wait a few minutes before they can do this.",
        ),
        (
            Some(WsErrorCode::BadRequest),
            "Couldn't set your custom status. Try again.",
        ),
        (None, "Couldn't set your custom status. Try again."),
    ] {
        rig.offer(1, LiveAlert::CustomStatusRefused(code), cx);
        let toast = cx.update(|cx| toast::shown(cx).pop().unwrap());
        assert_eq!((toast.kind, &*toast.message), (ToastKind::Error, text));
    }
    assert!(rig.notices().is_empty());
}

#[path = "alerts/places.rs"]
mod places;

/// An iPhone is asked for the right to notify once: not before the sign-in,
/// and not again when a second server follows or the list changes.
#[gpui::test]
fn the_right_to_notify_is_asked_once_after_the_first_sign_in(cx: &mut TestAppContext) {
    let asked = Arc::new(AtomicU32::new(0));
    let models = cx.update(|cx| {
        let (m, asked) = (fixtures::models(cx), Arc::clone(&asked));
        let ask = move || {
            asked.fetch_add(1, Ordering::Relaxed);
        };
        alerts::permission::ask_after_sign_in(&m, ask, cx);
        m
    });
    let servers = cx.update(|cx| models.read(cx).servers.clone());
    servers.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(asked.load(Ordering::Relaxed), 0, "nobody signed in yet");

    for n in [1, 2] {
        cx.update(|cx| fixtures::load(&models, session(n), 5, cx));
        servers.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(asked.load(Ordering::Relaxed), 1);
    }
}

/// A phone shows a popup while the app is in front, for what is not open.
#[gpui::test]
fn a_phone_in_front_still_shows_a_popup(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look_at(true, true, cx);
    cx.update(|cx| owncord_ui::Theme::set_touch(true, cx));
    rig.offer(1, chat(GENERAL, 6, FOX), cx);
    assert!(rig.notices().is_empty(), "it is being read");
    rig.offer(1, chat(GAMES, 7, FOX), cx);
    assert_eq!(rig.notices().len(), 1);
}
