//! What a DM call does outside its card (D-307): the ring, the notice and
//! the toasts, over the sample session. A recording output and a recording
//! notifier stand in for the system.

#![allow(
    clippy::unwrap_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Entity, Subscription, TestAppContext};
use owncord_app::{alerts, call_alerts, chat, notifications, sounds};
use owncord_client::platform::{Notice, NoticeTag, Notifier};
use owncord_client::settings::registry;
use owncord_client::sounds::{AppSound, Playback, SoundOut};
use owncord_client::types::{
    AlertSink as _, CallEvent, CallsView, ChannelId, DeltaGroup, DeltaKind, DmCallOutcome,
    IncomingCall, LiveAlert, MemberRow, OutgoingCall, Rev, RingPhase, SessionId, UserId,
    UserStatus, VoiceRoomWarning,
};
use owncord_client::{AlertQueue, SettingValue, SettingsStore};
use owncord_ui::ToastKind;
use owncord_ui::toast::{clear, shown};
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

#[derive(Default)]
struct Recorder {
    played: Mutex<Vec<AppSound>>,
    stopped: Mutex<Vec<AppSound>>,
    all: Mutex<Vec<AppSound>>,
    notices: Mutex<Vec<Notice>>,
    withdrawn: Mutex<Vec<NoticeTag>>,
}

impl SoundOut for Recorder {
    fn play(&self, playback: Playback, _: &str) -> u64 {
        self.played.lock().unwrap().push(playback.sound);
        let mut all = self.all.lock().unwrap();
        all.push(playback.sound);
        all.len() as u64
    }
    fn stop(&self, id: u64) {
        let sound = self.all.lock().unwrap()[usize::try_from(id).unwrap() - 1];
        self.stopped.lock().unwrap().push(sound);
    }
}

impl Notifier for Recorder {
    fn show(&self, notice: Notice) {
        self.notices.lock().unwrap().push(notice);
    }
    fn withdraw(&self, tag: &NoticeTag) {
        self.withdrawn.lock().unwrap().push(tag.clone());
    }
}

/// `ann` (user 5, whose handle is [`HANDLE`]) in a 1:1, and a group.
const DM: i64 = 50;
const GROUP: i64 = 51;
const HANDLE: &str = "ab_1987";

struct Rig {
    models: Entity<ViewModels>,
    out: Arc<Recorder>,
    store: Arc<SettingsStore>,
    queue: AlertQueue,
    dnd: Cell<bool>,
    _follows: Vec<Subscription>,
}

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

fn channel(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

fn incoming(dm: i64) -> IncomingCall {
    IncomingCall {
        channel: channel(dm),
        from: UserId::new(5).unwrap(),
        username: HANDLE.into(),
        until: Instant::now() + Duration::from_secs(30),
    }
}

fn rings(dm: i64) -> CallsView {
    CallsView {
        incoming: Some(incoming(dm)),
        ..CallsView::default()
    }
}

fn own(dm: i64, phase: RingPhase) -> CallsView {
    CallsView {
        outgoing: Some(OutgoingCall {
            channel: channel(dm),
            phase,
            pending: Arc::from([UserId::new(5).unwrap()]),
        }),
        ..CallsView::default()
    }
}

fn ringing() -> RingPhase {
    RingPhase::Ringing {
        until: Instant::now() + Duration::from_secs(30),
    }
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let out = Arc::new(Recorder::default());
    let store = Arc::new(SettingsStore::new());
    let (models, follows) = cx.update(|cx| {
        owncord_ui::init(cx);
        alerts::install(Arc::clone(&out) as _, cx);
        notifications::follow(Arc::clone(&store), cx);
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(), 5, cx);
        let dms = vec![
            fixtures::dm(DM, "ann", 5, "hi"),
            fixtures::group(GROUP, "Raid", None, &[2, 5], "hi"),
        ];
        fixtures::set_dms(&m, session(), dms, cx);
        let mut ann = MemberRow::new(UserId::new(5).unwrap(), "ann");
        ann.username = HANDLE.into();
        let row = DeltaKind::MemberChanged { row: Arc::new(ann) };
        m.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(101), vec![row]), cx);
        });
        m.update(cx, |m, cx| {
            m.servers
                .update(cx, |s, _| s.set_user(session(), UserId::new(1).unwrap()));
        });
        let mut follows = vec![sounds::install(
            Arc::clone(&out) as _,
            Arc::clone(&store),
            Rc::new(|_| true),
            &m,
            cx,
        )];
        follows.push(call_alerts::install(&store, &m, cx));
        (m, follows)
    });
    cx.run_until_parked();
    let rig = Rig {
        models,
        out,
        store,
        queue: AlertQueue::new(|| {}),
        dnd: Cell::new(false),
        _follows: follows,
    };
    rig.look(false, None, cx);
    rig
}

impl Rig {
    /// The calls changed and `events` came with it, as the pump hands them
    /// over.
    fn turn(&self, mut calls: CallsView, events: Vec<CallEvent>, cx: &mut TestAppContext) {
        calls.dnd = self.dnd.get();
        for e in events {
            self.queue.offer(session(), LiveAlert::Call(e));
        }
        cx.update(|cx| {
            fixtures::set_calls(&self.models, session(), calls, cx);
            alerts::drain(&self.queue, &self.models, cx);
        });
        cx.run_until_parked();
    }

    fn ring(&self, dm: i64, cx: &mut TestAppContext) {
        self.turn(rings(dm), vec![CallEvent::Ringing(incoming(dm))], cx);
    }

    fn look(&self, focused: bool, dm: Option<i64>, cx: &mut TestAppContext) {
        self.models.update(cx, |m, cx| {
            m.navigator.update(cx, |n, _| {
                n.open_channel(session(), channel(dm.unwrap_or(1)));
                n.set_window_focused(focused);
            });
        });
        cx.run_until_parked();
    }

    fn pass(&self, time: Duration, cx: &mut TestAppContext) {
        cx.executor().advance_clock(time);
        cx.run_until_parked();
    }

    fn set(&self, key: &str, on: bool, cx: &mut TestAppContext) {
        self.store.set(key, SettingValue::Bool(on)).unwrap();
        cx.run_until_parked();
    }

    fn status(&self, status: UserStatus, cx: &mut TestAppContext) {
        self.dnd.set(status == UserStatus::Dnd);
        let calls = self.models.read_with(cx, |m, cx| {
            m.calls.read(cx).of(session()).cloned().unwrap_or_default()
        });
        self.turn(calls, vec![], cx);
    }

    fn heard(&self) -> Vec<AppSound> {
        std::mem::take(&mut *self.out.played.lock().unwrap())
    }

    fn cut(&self) -> Vec<AppSound> {
        std::mem::take(&mut *self.out.stopped.lock().unwrap())
    }

    fn titles(&self) -> Vec<String> {
        let notices = std::mem::take(&mut *self.out.notices.lock().unwrap());
        notices.into_iter().map(|n| n.title).collect()
    }

    fn withdrawn(&self) -> usize {
        std::mem::take(&mut *self.out.withdrawn.lock().unwrap()).len()
    }
}

fn said(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        let texts = shown(cx).into_iter().map(|t| t.message).collect();
        clear(cx);
        texts
    })
}

const RING: Duration = Duration::from_millis(2_800);
const RINGBACK: Duration = Duration::from_secs(3);

#[gpui::test]
fn a_call_rings_until_it_is_over_and_its_notice_goes_with_it(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.ring(DM, cx);
    assert_eq!(rig.heard(), [AppSound::Ring]);
    rig.pass(RING * 2, cx);
    assert_eq!(rig.heard().len(), 2, "again and again");
    let notice = rig.out.notices.lock().unwrap()[0].clone();
    assert_eq!(notice.title, "ann is calling you");
    assert_eq!(notice.body, "Voice call");
    assert_eq!(notice.target.channel, channel(DM));
    assert!(notice.tag.call, "a message in the DM leaves it alone");
    assert_eq!(rig.withdrawn(), 0);

    rig.cut();
    rig.titles();
    rig.turn(CallsView::default(), vec![], cx);
    assert_eq!(rig.cut(), [AppSound::Ring], "cut, not left to end");
    assert_eq!(rig.withdrawn(), 1);
    rig.pass(RING * 3, cx);
    assert!(rig.heard().is_empty());
    assert!(said(cx).is_empty(), "answered or declined: nothing to say");
}

#[gpui::test]
fn a_missed_call_is_said_and_a_replaced_one_only_here(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.ring(DM, cx);
    rig.titles();
    let missed = vec![CallEvent::Missed(incoming(DM))];
    rig.turn(CallsView::default(), missed, cx);
    assert_eq!(rig.withdrawn(), 1, "before the missed one takes its place");
    assert_eq!(rig.titles(), ["Missed call from ann"]);
    assert_eq!(said(cx), ["Missed call from ann"]);

    rig.ring(GROUP, cx);
    rig.titles();
    let events = vec![
        CallEvent::Replaced(incoming(GROUP)),
        CallEvent::Ringing(incoming(DM)),
    ];
    rig.turn(rings(DM), events, cx);
    assert_eq!(rig.titles(), ["ann is calling you"]);
    assert_eq!(said(cx), ["Missed call in Raid"]);
    rig.turn(rings(GROUP), vec![CallEvent::Replaced(incoming(DM))], cx);
    assert_eq!(said(cx), ["Missed call from ann"]);
}

/// Somebody the member list does not know is named by their handle.
#[gpui::test]
fn a_caller_nobody_knows_is_named_by_the_handle(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let stranger = IncomingCall {
        from: UserId::new(99).unwrap(),
        ..incoming(DM)
    };
    let missed = vec![CallEvent::Missed(stranger)];
    rig.turn(CallsView::default(), missed, cx);
    assert_eq!(said(cx), ["Missed call from ab_1987"]);
}

/// With more servers the toast says which one, but not its address while
/// streaming.
#[gpui::test]
fn a_missed_call_names_its_server_when_there_are_more(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let miss = |cx: &mut TestAppContext| {
        rig.ring(DM, cx);
        let missed = vec![CallEvent::Missed(incoming(DM))];
        rig.turn(CallsView::default(), missed, cx);
        said(cx)
    };
    rig.models.update(cx, |m, cx| {
        m.servers.update(cx, |s, _| {
            s.signed_in("club:8443", "Book club", SessionId::new(2).unwrap());
        });
    });
    assert_eq!(miss(cx), ["Missed call from ann \u{b7} chat.example:8443"]);
    cx.update(|cx| owncord_ui::streamer::set(true, cx));
    let covered = miss(cx).remove(0);
    assert!(!covered.contains("chat.example"), "{covered}");
}

/// The system's notices of a call name nobody while streaming.
#[gpui::test]
fn call_notices_name_no_caller_while_streaming(cx: &mut TestAppContext) {
    let rig = rig(cx);
    cx.update(|cx| owncord_ui::streamer::set(true, cx));
    rig.ring(DM, cx);
    let missed = vec![CallEvent::Missed(incoming(DM))];
    rig.turn(CallsView::default(), missed, cx);
    let notices = std::mem::take(&mut *rig.out.notices.lock().unwrap());
    let said: Vec<_> = (notices.iter().map(|n| (&*n.title, &*n.body))).collect();
    assert_eq!(
        said,
        [("OwnCord", "Incoming call"), ("OwnCord", "Missed call")]
    );
}

/// Edge case: a call that ends in the turn it began in leaves no notice.
#[gpui::test]
fn a_call_that_is_over_at_once_shows_no_ringing_notice(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let events = vec![
        CallEvent::Ringing(incoming(DM)),
        CallEvent::Missed(incoming(DM)),
    ];
    rig.turn(CallsView::default(), events, cx);
    assert_eq!(rig.titles(), ["Missed call from ann"]);
    assert!(rig.heard().is_empty());
}

/// Edge case: the event comes a turn before the state that shows the call.
#[gpui::test]
fn a_call_told_early_is_noticed_once_it_rings(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let early = || vec![CallEvent::Ringing(incoming(DM))];
    rig.turn(CallsView::default(), early(), cx);
    assert!(rig.titles().is_empty());
    rig.turn(rings(DM), vec![], cx);
    assert_eq!(rig.titles(), ["ann is calling you"]);
    rig.turn(rings(DM), vec![], cx);
    assert!(rig.titles().is_empty(), "once");

    // One that ended before it showed stays quiet.
    rig.turn(CallsView::default(), early(), cx);
    let missed = vec![CallEvent::Missed(incoming(DM))];
    rig.turn(CallsView::default(), missed, cx);
    rig.titles();
    rig.turn(rings(DM), vec![], cx);
    assert!(rig.titles().is_empty());
}

/// Edge case: the user is on Do Not Disturb at another server than the one
/// on screen.
#[gpui::test]
fn do_not_disturb_counts_where_the_call_is(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let there = |calls, cx: &mut TestAppContext| {
        cx.update(|cx| {
            fixtures::set_calls(&rig.models, SessionId::new(2).unwrap(), calls, cx);
        });
        cx.run_until_parked();
    };
    let dnd = |dnd| CallsView { dnd, ..rings(DM) };
    // The member list turns to that server, with one row in it.
    let row = Arc::new(MemberRow::new(UserId::new(9).unwrap(), "bob"));
    let member = DeltaKind::MemberChanged { row };
    let group = DeltaGroup::new(SessionId::new(2).unwrap(), Rev(91), vec![member]);
    rig.models.update(cx, |m, cx| m.apply_group(group, cx));
    there(dnd(true), cx);
    assert!(rig.heard().is_empty());
    there(dnd(false), cx);
    assert_eq!(rig.heard(), [AppSound::Ring]);
    // The one here silences only the calls here.
    rig.status(UserStatus::Dnd, cx);
    assert!(rig.cut().is_empty());
    rig.ring(DM, cx);
    there(CallsView::default(), cx);
    assert_eq!(rig.cut(), [AppSound::Ring]);
}

/// Edge cases: the ring fails after the user left the call, and somebody
/// comes after it failed.
#[gpui::test]
fn a_ring_that_never_went_out_is_said_away_from_its_panel(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let fail = |dm, cx: &mut TestAppContext| {
        cx.update(|cx| call_alerts::not_rung(&rig.models, session(), channel(dm), true, cx));
        said(cx)
    };
    let people = |dm, users: &[i64], cx: &mut TestAppContext| {
        cx.update(|cx| {
            fixtures::set_voice(&rig.models, session(), dm, users, cx);
            fixtures::call_in(&rig.models, session(), dm, Duration::ZERO, cx);
        });
    };
    let kept = |cx: &mut TestAppContext| {
        rig.models
            .read_with(cx, |m, cx| m.calls.read(cx).failed().is_some())
    };
    let text = "Your call did not go out";
    assert!(fail(DM, cx).is_empty() && !kept(cx), "not in that call");
    people(DM, &[1], cx);
    assert_eq!(fail(DM, cx), [text]);
    rig.look(true, Some(DM), cx);
    assert!(fail(DM, cx).is_empty() && kept(cx), "the panel says it");
    people(DM, &[1, 5], cx);
    assert!(!kept(cx), "ann came");
    assert!(fail(DM, cx).is_empty() && !kept(cx), "she is there");

    // In a group the others were not rung.
    people(GROUP, &[1, 5], cx);
    assert_eq!(fail(GROUP, cx), [text]);
    assert!(!kept(cx));
    people(GROUP, &[1], cx);
    fail(GROUP, cx);
    assert!(kept(cx));
    people(DM, &[1], cx);
    assert!(!kept(cx), "another call");
}

/// Edge cases: the call was lost and joined again before it could ring, and
/// a call that the server refused.
#[gpui::test]
fn a_call_that_came_back_without_its_ring_says_so(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look(true, None, cx);
    let calls = rig.models.read_with(cx, |m, _| m.calls.clone());
    let not_joined = |number, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let models = rig.models.downgrade();
            let dm = (session(), channel(DM));
            chat::rang(&models, dm, number, DmCallOutcome::NotJoined, cx);
        });
        said(cx)
    };
    let refused = calls.update(cx, |c, _| c.try_ring());
    assert!(not_joined(refused, cx).is_empty(), "in no call");

    cx.update(|cx| {
        fixtures::set_voice(&rig.models, session(), DM, &[1], cx);
        fixtures::call_in(&rig.models, session(), DM, Duration::ZERO, cx);
    });
    let [older, newer] = [(); 2].map(|()| calls.update(cx, |c, _| c.try_ring()));
    assert!(not_joined(older, cx).is_empty(), "the newer one goes on");
    assert_eq!(not_joined(newer, cx), ["Your call did not go out"]);
    assert!(calls.read_with(cx, |c, _| c.failed().is_some()));
}

#[gpui::test]
fn focus_do_not_disturb_and_the_switches_are_heeded(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.look(true, None, cx);
    rig.ring(DM, cx);
    assert!(rig.titles().is_empty(), "the card is in view");
    assert_eq!(rig.heard(), [AppSound::Ring]);

    // In the middle of a ring: off cuts it, on brings it back.
    rig.set(registry::SOUND_RING, false, cx);
    assert_eq!(rig.cut(), [AppSound::Ring]);
    rig.pass(RING * 2, cx);
    assert!(rig.heard().is_empty());
    rig.set(registry::SOUND_RING, true, cx);
    assert_eq!(rig.heard(), [AppSound::Ring]);
    rig.status(UserStatus::Dnd, cx);
    assert_eq!(rig.cut(), [AppSound::Ring]);
    rig.turn(CallsView::default(), vec![], cx);

    rig.look(false, None, cx);
    rig.ring(DM, cx);
    assert!(rig.titles().is_empty() && rig.heard().is_empty());
    let missed = vec![CallEvent::Missed(incoming(DM))];
    rig.turn(CallsView::default(), missed, cx);
    assert!(rig.titles().is_empty());
    assert_eq!(said(cx), ["Missed call from ann"], "it stays in the app");

    rig.status(UserStatus::Online, cx);
    rig.set(registry::DESKTOP_NOTIFICATIONS, false, cx);
    rig.ring(DM, cx);
    assert!(rig.titles().is_empty());
    assert_eq!(rig.heard(), [AppSound::Ring]);
}

/// Edge case: a call comes in while the user's own rings: it takes the
/// ringback's place until it ends.
#[gpui::test]
fn the_ringback_gives_way_to_a_call_and_comes_back(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.turn(own(DM, ringing()), vec![], cx);
    rig.pass(RINGBACK, cx);
    assert_eq!(rig.heard(), [AppSound::Ringback; 2]);
    let both = CallsView {
        incoming: Some(incoming(GROUP)),
        ..own(DM, ringing())
    };
    rig.turn(both.clone(), vec![], cx);
    assert_eq!(rig.cut(), [AppSound::Ringback]);
    assert_eq!(rig.heard(), [AppSound::Ring]);
    // A ring that makes no sound takes no other's place.
    rig.set(registry::SOUND_RING, false, cx);
    assert_eq!(rig.heard(), [AppSound::Ringback]);
    rig.set(registry::SOUND_RING, true, cx);
    rig.heard();
    rig.turn(own(DM, ringing()), vec![], cx);
    assert_eq!(rig.heard(), [AppSound::Ringback]);
}

#[gpui::test]
fn a_call_nobody_takes_ends_with_a_tone_and_says_why(cx: &mut TestAppContext) {
    let rig = rig(cx);
    for (phase, text) in [
        (RingPhase::Declined, "ann declined"),
        (RingPhase::NoAnswer, "No answer"),
        (RingPhase::Offline, "ann is offline"),
    ] {
        rig.turn(own(DM, ringing()), vec![], cx);
        rig.heard();
        rig.turn(own(DM, phase), vec![], cx);
        assert_eq!(rig.heard(), [AppSound::CallEnded], "{phase:?}");
        assert_eq!(said(cx), [text]);
        // Said once.
        let mut again = own(DM, phase);
        again.waiting = Arc::from([channel(GROUP)]);
        rig.turn(again, vec![], cx);
        assert!(rig.heard().is_empty() && said(cx).is_empty());
    }
    // The panel in the DM says it there.
    rig.look(true, Some(DM), cx);
    rig.turn(own(DM, ringing()), vec![], cx);
    rig.heard();
    rig.turn(own(DM, RingPhase::Declined), vec![], cx);
    assert_eq!(rig.heard(), [AppSound::CallEnded]);
    assert!(said(cx).is_empty());
    // An answered call ends without a word.
    rig.turn(own(DM, ringing()), vec![], cx);
    rig.heard();
    rig.turn(CallsView::default(), vec![], cx);
    assert!(rig.heard().is_empty() && said(cx).is_empty());
}

/// The status goes to every server, so the notice names the one that said no.
#[gpui::test]
fn a_refused_status_names_its_server(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.queue.offer(session(), LiveAlert::StatusRefused);
    cx.update(|cx| alerts::drain(&rig.queue, &rig.models, cx));
    assert_eq!(
        said(cx),
        ["Couldn't change your status on chat.example:8443. Try again."]
    );
    // One without a name goes by its address, which streamer mode masks.
    cx.update(|cx| {
        owncord_ui::toast::clear(cx);
        owncord_ui::streamer::set(true, cx);
    });
    rig.queue.offer(session(), LiveAlert::StatusRefused);
    cx.update(|cx| alerts::drain(&rig.queue, &rig.models, cx));
    assert_eq!(
        said(cx),
        ["Couldn't change your status on ••••••••. Try again."]
    );
}

#[gpui::test]
fn a_refused_ring_and_a_nearly_full_room_are_said(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let refused = |dm, cx: &mut TestAppContext| {
        cx.update(|cx| {
            call_alerts::needs_acceptance(&rig.models, session(), channel(dm), cx);
        });
        said(cx)
    };
    assert_eq!(
        refused(DM, cx),
        ["Calls work once ann accepts your message request"]
    );
    // On screen the conversation says it itself, except in a group.
    rig.look(true, Some(DM), cx);
    assert!(refused(DM, cx).is_empty());
    rig.look(true, Some(GROUP), cx);
    assert_eq!(refused(GROUP, cx).len(), 1);
    assert_eq!(
        refused(999, cx),
        ["Calls work once the other person accepts your message request"]
    );
    let room = |id, limit| VoiceRoomWarning {
        channel_id: channel(id),
        users: 45,
        limit,
        measured: 40,
    };
    for (warning, text) in [
        (
            room(fixtures::LOUNGE, 50),
            "Lounge has 45 people in voice. Its limit is 50. You can change it in the admin panel.",
        ),
        (
            room(999, 0),
            "A voice channel has 45 people in voice. Voice channels with more than 40 were not tested on a small server.",
        ),
    ] {
        rig.queue
            .offer(session(), LiveAlert::VoiceRoomWarning(warning));
        cx.update(|cx| alerts::drain(&rig.queue, &rig.models, cx));
        let toast = cx.update(|cx| shown(cx).pop().unwrap());
        assert_eq!((toast.kind, &*toast.message), (ToastKind::Warning, text));
        said(cx);
    }
}
