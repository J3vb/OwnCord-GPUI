//! Plays the app's sounds (D-231): one volume, one style and a switch per
//! sound from the settings, on the chosen output device. Do Not Disturb and
//! being deafened in a call silence them all; a preview in Settings skips
//! every gate.
//!
//! The call's own sounds follow the voice view model here
//! ([`VoiceSounds`] decides); a message's chime comes from `alerts`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, BorrowAppContext as _, Entity, Global, Subscription, Task};
use owncord_client::settings::registry;
use owncord_client::sounds::{AppSound, Playback, SoundOut, SoundStyle, SoundSwitch};
use owncord_client::types::{CallStatus, SessionId};
use owncord_client::{SettingGroup, SettingsStore};
use owncord_viewmodel::{ViewModels, VoiceSounds};

/// Whether a session still runs, as the client knows it: the server list
/// shows an ending one until its teardown is done.
pub type SignedIn = Rc<dyn Fn(SessionId) -> bool>;

/// The app's sounds: where they go, and what the call last looked like.
struct Sounds {
    out: Arc<dyn SoundOut>,
    store: Arc<SettingsStore>,
    call: VoiceSounds,
    signed_in: SignedIn,
    /// The server of the newest call, kept for the sounds after it ends.
    call_session: Option<SessionId>,
    /// The earliest due time the timer waits for, and the task that waits.
    timer: Option<(Instant, Task<()>)>,
}

impl Global for Sounds {}

/// Plays sounds on `out` as `store` says from now on, those of the call
/// included while the returned subscription lives.
pub fn install(
    out: Arc<dyn SoundOut>,
    store: Arc<SettingsStore>,
    signed_in: SignedIn,
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> Subscription {
    let voice = models.read(cx).voice.clone();
    let call = VoiceSounds::new(voice.read(cx).view());
    cx.set_global(Sounds {
        out,
        store,
        call,
        signed_in,
        call_session: None,
        timer: None,
    });
    let models = models.downgrade();
    cx.observe(&voice, move |voice, cx| {
        let Some(models) = models.upgrade() else {
            return;
        };
        let view = voice.read(cx).view();
        let now = cx.background_executor().now();
        drive(&models, cx, |call, play| call.update(view, now, play));
    })
}

/// Runs `step` on the call's rules with the sounds behind their gates, then
/// waits for what comes due next.
fn drive(
    models: &Entity<ViewModels>,
    cx: &mut App,
    step: impl FnOnce(&mut VoiceSounds, &mut dyn FnMut(AppSound) -> bool),
) {
    let held = models.read(cx).voice.read(cx).place().map(|p| p.0);
    let call = cx.update_global::<Sounds, _>(|s, _| {
        s.call_session = held.or(s.call_session);
        s.call_session
    });
    // Of the call's server, which need not be the one on screen.
    let dnd = call.is_some_and(|session| dnd_at(models.read(cx), session, cx));
    cx.update_global::<Sounds, _>(|s, cx| {
        let (out, store) = (Arc::clone(&s.out), Arc::clone(&s.store));
        step(&mut s.call, &mut |sound| {
            !dnd && start_switched(out.as_ref(), &store, sound, switch_of(sound))
        });
        s.rearm(models, cx);
    });
}

impl Sounds {
    /// Keeps one timer, at the rules' next due time.
    fn rearm(&mut self, models: &Entity<ViewModels>, cx: &mut App) {
        let due = self.call.due();
        if self.timer.as_ref().map(|(at, _)| *at) == due {
            return;
        }
        self.timer = due.map(|due| {
            let weak = models.downgrade();
            let clock = cx.background_executor().clone();
            let task = cx.spawn(async move |cx| {
                clock
                    .timer(due.saturating_duration_since(clock.now()))
                    .await;
                let Some(models) = weak.upgrade() else {
                    return;
                };
                cx.update(|cx| came_due(&models, cx));
            });
            (due, task)
        });
    }
}

fn came_due(models: &Entity<ViewModels>, cx: &mut App) {
    // This run consumes the timer; what is still pending gets a new one.
    let (spent, signed_in) =
        cx.update_global::<Sounds, _>(|s, _| (s.timer.take(), Rc::clone(&s.signed_in)));
    let now = cx.background_executor().now();
    drive(models, cx, |call, play| {
        call.poll(now, |s| signed_in(s), play);
    });
    // The task that runs this: dropped last.
    drop(spent);
}

/// The switch a call sound answers to.
fn switch_of(sound: AppSound) -> SoundSwitch {
    match sound {
        AppSound::Message => SoundSwitch::Message,
        AppSound::Mention => SoundSwitch::Mention,
        AppSound::Join | AppSound::Leave | AppSound::Moved => SoundSwitch::JoinLeave,
        AppSound::Mute | AppSound::Unmute | AppSound::Deafen | AppSound::Undeafen => {
            SoundSwitch::MuteDeafen
        }
        AppSound::TalkOn | AppSound::TalkOff => SoundSwitch::Talk,
        AppSound::StreamStart
        | AppSound::StreamEnd
        | AppSound::ViewerJoin
        | AppSound::ViewerLeave => SoundSwitch::Stream,
        AppSound::ConnectionLost => SoundSwitch::Connection,
        AppSound::Ring => SoundSwitch::Ring,
        AppSound::Ringback | AppSound::CallEnded => SoundSwitch::Ringback,
    }
}

fn start_switched(
    out: &dyn SoundOut,
    store: &SettingsStore,
    sound: AppSound,
    switch: SoundSwitch,
) -> bool {
    store.group(SettingGroup::Notifications).bool(switch.key())
        && start(out, store, sound).is_some()
}

/// Starts `sound` at the set volume and style; `None` when the volume is 0.
fn start(out: &dyn SoundOut, store: &SettingsStore, sound: AppSound) -> Option<(u64, Duration)> {
    let set = store.group(SettingGroup::Notifications);
    let percent = u8::try_from(set.int(registry::SOUND_VOLUME)).unwrap_or(100);
    if percent == 0 {
        return None;
    }
    let playback = Playback {
        sound,
        style: SoundStyle::from_setting(set.text(registry::SOUND_STYLE)),
        volume: f32::from(percent) / 100.,
    };
    let voice = store.group(SettingGroup::Voice);
    let id = out.play(playback, voice.text(registry::OUTPUT_DEVICE));
    Some((id, playback.length()))
}

/// Plays a message's chime; the alert policy already asked its switch and
/// Do Not Disturb. Silent while the user is deafened in a call.
pub fn chime(sound: AppSound, models: &ViewModels, cx: &App) {
    if !deafened(models, cx) {
        play(sound, cx);
    }
}

/// The user is deafened in a call.
pub(crate) fn deafened(models: &ViewModels, cx: &App) -> bool {
    let voice = models.voice.read(cx);
    voice.controls().deafened() && *voice.status() != CallStatus::Idle
}

/// Whether the user left `switch` on; off without [`install`].
pub(crate) fn switched_on(switch: SoundSwitch, cx: &App) -> bool {
    cx.try_global::<Sounds>().is_some_and(|s| {
        let set = s.store.group(SettingGroup::Notifications);
        set.bool(switch.key())
    })
}

/// The style the user picked.
pub(crate) fn style(cx: &App) -> SoundStyle {
    cx.try_global::<Sounds>()
        .map_or_else(SoundStyle::default, |s| {
            let set = s.store.group(SettingGroup::Notifications);
            SoundStyle::from_setting(set.text(registry::SOUND_STYLE))
        })
}

/// Plays `sound`, whatever the switches say: its id and how long it sounds.
/// `None` when it would not be heard.
pub fn play(sound: AppSound, cx: &App) -> Option<(u64, Duration)> {
    let s = cx.try_global::<Sounds>()?;
    start(s.out.as_ref(), &s.store, sound)
}

/// Cuts sound `id`.
pub fn stop(id: u64, cx: &App) {
    if let Some(s) = cx.try_global::<Sounds>() {
        s.out.stop(id);
    }
}

/// The user is on Do Not Disturb at `session`, by what the session itself
/// says: the member list can hold another session's rows, or a few only.
pub fn dnd_at(models: &ViewModels, session: SessionId, cx: &App) -> bool {
    (models.calls.read(cx).of(session)).is_some_and(|c| c.dnd)
}
