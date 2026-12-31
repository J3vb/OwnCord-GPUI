//! The app's sounds (D-231) through the view models: what plays for a
//! message and for the call, and what the settings, Do Not Disturb and a
//! deafen keep quiet. A recording output stands in for the device.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

#[path = "common/recorder.rs"]
mod recorder;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Entity, Subscription, TestAppContext};
use owncord_app::alerts::{self, sounds};
use owncord_app::follow::notifications;
use owncord_client::settings::registry;
use owncord_client::sounds::{AppSound, Playback, SoundOut, SoundStyle};
use owncord_client::types::{
    AlertSink as _, CallStatus, CallsView, ChannelId, DeltaGroup, DeltaKind, LiveAlert,
    PresenceRow, Rev, RosterCounts, SessionId, SoundShareState, UserId, UserStatus, VoiceStateRow,
    VoiceWatching,
};
use owncord_client::{AlertQueue, SettingValue, SettingsStore};
use owncord_viewmodel::voice_sounds::LEAVE_GRACE;
use owncord_viewmodel::{NotifyLevels, ViewModels, fixtures};
use recorder::Recorder;

struct Rig {
    models: Entity<ViewModels>,
    out: Arc<Recorder>,
    store: Arc<SettingsStore>,
    /// The client still runs the session.
    signed_in: Rc<Cell<bool>>,
    _follows: Subscription,
}

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

/// The sample user is `owl` (user 1); `general` is channel 1.
fn rig(cx: &mut TestAppContext) -> Rig {
    let out = Arc::new(Recorder::default());
    let signed_in = Rc::new(Cell::new(true));
    let runs = Rc::clone(&signed_in);
    let store = Arc::new(SettingsStore::new());
    store
        .set(
            registry::NOTIFICATION_LEVEL,
            SettingValue::Text("all".into()),
        )
        .unwrap();
    let (models, follows) = cx.update(|cx| {
        alerts::install_silent(cx);
        notifications::follow(Arc::clone(&store), cx).detach();
        let m = fixtures::models(cx);
        fixtures::load(&m, session(), 5, cx);
        m.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| {
                s.set_user(session(), UserId::new(1).unwrap());
            });
            let settings = Arc::clone(&store);
            m.notify_levels.update(cx, |l, _| {
                *l = NotifyLevels::new(Arc::default(), settings);
            });
        });
        let sink: Arc<dyn SoundOut> = Arc::clone(&out) as _;
        let follows = sounds::install(
            sink,
            Arc::clone(&store),
            Rc::new(move |_| runs.get()),
            &m,
            cx,
        );
        (m, follows)
    });
    cx.run_until_parked();
    Rig {
        models,
        out,
        store,
        signed_in,
        _follows: follows,
    }
}

impl Rig {
    /// What played since the last call.
    fn heard(&self) -> Vec<AppSound> {
        let played = std::mem::take(&mut *self.out.played.lock().unwrap());
        played.into_iter().map(|(p, _)| p.sound).collect()
    }

    fn set(&self, key: &str, value: SettingValue) {
        self.store.set(key, value).unwrap();
    }

    fn message(&self, id: i64, mentions_me: bool, cx: &mut TestAppContext) {
        let mentions = if mentions_me { vec![1] } else { vec![] };
        let msg = serde_json::from_value(serde_json::json!({
            "id": id,
            "channel_id": 1,
            "user": {"id": 2, "username": "fox_u"},
            "content": "anyone up?",
            "mentions": mentions,
            "timestamp": "2026-12-16T18:00:00Z",
        }))
        .unwrap();
        let queue = AlertQueue::new(|| {});
        queue.offer(session(), LiveAlert::Message(Arc::new(msg)));
        // A minute per message: no two fall into one burst.
        let at = Instant::now() + Duration::from_secs(60) * u32::try_from(id).unwrap();
        cx.update(|cx| alerts::drain_at(&queue, &self.models, at, cx));
    }

    fn join(&self, cx: &mut TestAppContext) {
        cx.update(|cx| fixtures::call(&self.models, session(), Duration::ZERO, cx));
        cx.run_until_parked();
    }

    fn hang_up(&self, cx: &mut TestAppContext) {
        self.models.update(cx, |m, cx| {
            m.set_call_status(CallStatus::Idle, Instant::now(), cx);
        });
        cx.run_until_parked();
        cx.executor().advance_clock(LEAVE_GRACE);
        cx.run_until_parked();
    }

    fn deafen(&self, cx: &mut TestAppContext) {
        self.models.update(cx, |m, cx| {
            m.toggle_deafen(Instant::now(), cx);
        });
        cx.run_until_parked();
    }

    /// The user's own status, in both places the session puts it.
    fn status(&self, status: UserStatus, cx: &mut TestAppContext) {
        let calls = Arc::new(CallsView {
            dnd: status == UserStatus::Dnd,
            ..CallsView::default()
        });
        let group = DeltaGroup::new(
            session(),
            Rev(90),
            vec![
                DeltaKind::PresenceChanged {
                    user: UserId::new(1).unwrap(),
                    presence: Arc::new(PresenceRow::new(status)),
                },
                DeltaKind::CallsChanged { calls },
            ],
        );
        self.models.update(cx, |m, cx| {
            m.apply_group(group, cx);
        });
        cx.run_until_parked();
    }
}

#[gpui::test]
fn a_message_chimes_as_the_settings_say_on_the_chosen_device(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.set(registry::OUTPUT_DEVICE, SettingValue::Text("out-1".into()));
    rig.set(registry::SOUND_VOLUME, SettingValue::Int(40));
    rig.set(registry::SOUND_STYLE, SettingValue::Text("classic".into()));
    rig.message(10, false, cx);
    let expected = Playback {
        sound: AppSound::Message,
        style: SoundStyle::Classic,
        volume: 0.4,
    };
    assert_eq!(
        *rig.out.played.lock().unwrap(),
        [(expected, "out-1".to_owned())]
    );
    rig.heard();

    rig.set(registry::SOUND_MESSAGE, SettingValue::Bool(false));
    rig.message(11, false, cx);
    assert!(rig.heard().is_empty());
    rig.message(12, true, cx);
    assert_eq!(rig.heard(), [AppSound::Mention], "its own switch");

    // The main switch silences those that are on, and no other group.
    rig.set(registry::SOUNDS_MESSAGES, SettingValue::Bool(false));
    rig.message(14, true, cx);
    assert!(rig.heard().is_empty());
    rig.set(registry::SOUNDS_MESSAGES, SettingValue::Bool(true));
    rig.set(registry::SOUNDS_VOICE, SettingValue::Bool(false));
    rig.message(15, true, cx);
    assert_eq!(rig.heard(), [AppSound::Mention]);

    // At no volume nothing is started at all, a preview included.
    rig.set(registry::SOUND_VOLUME, SettingValue::Int(0));
    rig.message(13, true, cx);
    assert_eq!(cx.update(|cx| sounds::play(AppSound::Join, cx)), None);
    assert!(rig.heard().is_empty());
}

#[gpui::test]
fn the_call_is_heard_and_a_switch_silences_its_part(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.join(cx);
    assert_eq!(rig.heard(), [AppSound::Join]);
    rig.models.update(cx, |m, cx| {
        m.toggle_mute(Instant::now(), cx);
    });
    cx.run_until_parked();
    assert_eq!(rig.heard(), [AppSound::Mute]);
    rig.hang_up(cx);
    assert_eq!(rig.heard(), [AppSound::Leave], "once its wait is over");

    rig.set(registry::SOUND_JOIN_LEAVE, SettingValue::Bool(false));
    rig.join(cx);
    rig.hang_up(cx);
    assert!(rig.heard().is_empty());
}

#[gpui::test]
fn a_shared_screen_is_heard_and_its_viewers_are_known(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let share = |screens: &[i64], cx: &mut TestAppContext| {
        cx.update(|cx| fixtures::lounge(&rig.models, session(), 3, &[], screens, cx));
        cx.run_until_parked();
        rig.heard()
    };
    // Shared before the join: no news.
    share(&[2], cx);
    rig.join(cx);
    assert_eq!(rig.heard(), [AppSound::Join]);
    assert_eq!(share(&[], cx), [AppSound::StreamEnd]);
    assert_eq!(share(&[1], cx), [AppSound::StreamStart]);

    let viewers = |cx: &mut TestAppContext| {
        let viewers = rig
            .models
            .read_with(cx, |m, cx| m.voice.read(cx).view().viewers);
        viewers.map(|v| v.into_iter().map(UserId::get).collect::<Vec<_>>())
    };
    assert_eq!(viewers(cx), Some(vec![]));
    let watches = |user: i64, whom: i64| VoiceWatching {
        user_id: UserId::new(user).unwrap(),
        user_ids: vec![UserId::new(whom).unwrap()],
        music_id: None,
    };
    let others = [watches(2, 1), watches(3, 2)];
    cx.update(|cx| fixtures::music(&rig.models, SoundShareState::Off, &[], &others, cx));
    assert_eq!(viewers(cx), Some(vec![2]));

    rig.set(registry::SOUND_STREAM, SettingValue::Bool(false));
    assert!(share(&[], cx).is_empty());
    assert_eq!(viewers(cx), None);
}

/// Edge case: Do Not Disturb and a deafen in a call silence every sound,
/// but not the one somebody asks for in Settings.
#[gpui::test]
fn do_not_disturb_and_a_deafen_are_quiet(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.status(UserStatus::Dnd, cx);
    rig.message(10, true, cx);
    rig.join(cx);
    assert!(rig.heard().is_empty());
    assert!(cx.update(|cx| sounds::play(AppSound::Join, cx)).is_some());
    rig.heard();

    rig.status(UserStatus::Online, cx);
    rig.deafen(cx);
    assert_eq!(rig.heard(), [AppSound::Deafen]);
    rig.message(11, true, cx);
    assert!(rig.heard().is_empty(), "deafened in the call");
    rig.hang_up(cx);
    rig.message(12, true, cx);
    assert_eq!(
        rig.heard(),
        [AppSound::Mention],
        "no call to be deafened in"
    );
}

/// A moderator's deafen is heard and then silences the app, as the user's own
/// does.
#[gpui::test]
fn a_moderators_deafen_is_quiet_too(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let own_row = |deafened| VoiceStateRow {
        channel_id: ChannelId::new(fixtures::LOUNGE).unwrap(),
        user_id: UserId::new(1).unwrap(),
        muted: false,
        deafened: false,
        server_muted: deafened,
        server_deafened: deafened,
        camera: false,
        screenshare: false,
    };
    let moderate = |deafened, rev, cx: &mut TestAppContext| {
        let roster = [own_row(deafened)].into();
        let row = DeltaKind::VoiceRosterChanged {
            roster,
            counts: RosterCounts::default(),
        };
        rig.models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(rev), vec![row]), cx);
        });
        cx.run_until_parked();
    };
    moderate(false, 91, cx);
    rig.join(cx);
    rig.heard();
    moderate(true, 92, cx);
    assert_eq!(rig.heard(), [AppSound::Deafen]);
    rig.message(11, true, cx);
    assert!(rig.heard().is_empty());
    moderate(false, 93, cx);
    rig.message(12, true, cx);
    assert_eq!(rig.heard(), [AppSound::Undeafen, AppSound::Mention]);
}

/// Edge case: a sign-out ends the call first, and the server list hears of
/// it only once the teardown is done: no leave sound. And a preview's stop reaches the output.
#[gpui::test]
fn a_sign_out_makes_no_leave_sound(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.join(cx);
    rig.heard();
    rig.signed_in.set(false);
    rig.hang_up(cx);
    rig.models.update(cx, |m, cx| {
        m.servers.update(cx, |s, _| s.session_ended(session()));
    });
    assert!(rig.heard().is_empty());

    let (id, length) = cx.update(|cx| sounds::play(AppSound::Mention, cx)).unwrap();
    assert!(length > Duration::ZERO);
    cx.update(|cx| sounds::stop(id, cx));
    assert_eq!(*rig.out.stopped.lock().unwrap(), [id]);
}
