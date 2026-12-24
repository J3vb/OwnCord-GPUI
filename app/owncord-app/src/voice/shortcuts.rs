//! The keyboard shortcuts for mute and deafen: Ctrl+Shift with the key the
//! user picked (M and D at first), and Ctrl+M and Ctrl+D as second keys.
//!
//! In our own window the shell passes its key presses to [`window::key_down`].
//! While a call runs, the operating system's side (`global_keys`, D-303)
//! sees the Ctrl+Shift keys too, whatever app is in front. Where it looks at
//! the keyboard, the window leaves those to it, so one press toggles once; a
//! portal keeps the keys it bound from us, so a press that comes here is
//! ours. Outside a call nothing is watched.
//!
//! The push-to-talk key opens and closes the microphone right where its
//! event arrives ([`talk::TalkKey`], D-308): a release that waited for a busy UI
//! thread would go on sending. The UI follows with what it shows. After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/pages/main-page/globalVoiceKeys.ts` and
//! `Client/src/features/settings/GlobalKeybinds.ts`.

pub(crate) mod page;
pub mod system;
mod talk;
pub mod window;

use std::sync::Arc;
use std::time::Instant;

use feat_settings::KeysNow;
use gpui::{App, AppContext as _, Entity, Global, Subscription, Task};
use owncord_client::platform::global_keys::{
    Backend, GlobalKeys, Held, KeyCode, KeysStatus, Watched,
};
use owncord_client::settings::registry;
use owncord_client::types::{CallStatus, SessionId};
use owncord_client::{ClientHandle, SettingGroup, SettingsStore};
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::{ViewModels, VoiceControl};

use talk::{Gate, TalkKey, show_talk};

/// What a shortcut toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Toggle {
    Mute,
    Deafen,
    /// Leaves the call.
    Disconnect,
    /// Streamer mode, in a call or not.
    Streamer,
}

/// The keys the user picked, as the store has them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Picked {
    /// Push-to-talk, while that is the input mode.
    talk: Option<KeyCode>,
    /// The push-to-talk key in any input mode.
    talk_key: Option<KeyCode>,
    mute: Option<KeyCode>,
    deafen: Option<KeyCode>,
    disconnect: Option<KeyCode>,
    streamer: Option<KeyCode>,
}

/// Where the user's own mute and deafen go; the client outside tests.
pub(crate) type Send = Box<dyn Fn(VoiceControl)>;

/// Where leaving the call goes.
pub(crate) type Leave = Box<dyn Fn(SessionId)>;

struct VoiceKeys {
    settings: Arc<SettingsStore>,
    models: Entity<ViewModels>,
    send: Send,
    leave: Leave,
    talk: Arc<TalkKey>,
    /// Push-to-talk is in use: picked, with a key the operating system's
    /// side can see.
    armed: bool,
    /// The user picked push-to-talk and is in a call where it cannot work.
    failing: bool,
    /// The last release still waits out its delay.
    closing: Option<Task<()>>,
    /// The releases of `talk` shown so far.
    released: u64,
    /// The operating system's side, in a real run.
    global: Option<Arc<GlobalKeys>>,
    /// What it was last told to watch.
    watched: Watched,
    /// The key of the last shortcut, while it is down in our window: X11
    /// sends a held key as new presses (G-661).
    down: Option<String>,
    /// The keys page shows: the keys are watched outside a call too.
    testing: bool,
    /// How many places show the microphone's level: the push-to-talk key is
    /// watched outside a call too.
    levels: usize,
    /// A key is being picked there: no press toggles anything.
    picking: bool,
    /// What the page shows of the keys.
    now: Entity<KeysNow>,
    /// The keys that are down, as the operating system's side sees them.
    seen: Held,
    /// The shortcut that is down in our window only.
    here: Held,
}

impl Global for VoiceKeys {}

impl VoiceKeys {
    /// A saved code that names no usable key is no key, and a key that two
    /// shortcuts have is the first one's: doing both would undo itself.
    fn picked(&self) -> Picked {
        let voice = self.settings.group(SettingGroup::Voice);
        let code = |name| i32::try_from(voice.int(name)).ok();
        let key = |name| code(name).and_then(KeyCode::shortcut);
        let mute = key(registry::MUTE_KEY);
        let deafen = key(registry::DEAFEN_KEY).filter(|k| Some(*k) != mute);
        let disconnect =
            key(registry::DISCONNECT_KEY).filter(|k| Some(*k) != mute && Some(*k) != deafen);
        let talk_key = code(registry::PUSH_TO_TALK_KEY).and_then(KeyCode::push_to_talk);
        Picked {
            talk: talk_key.filter(|_| self.talks_by_key()),
            talk_key,
            mute,
            deafen,
            disconnect,
            streamer: key(registry::STREAMER_KEY)
                .filter(|k| ![mute, deafen, disconnect].contains(&Some(*k))),
        }
    }

    /// Watches the picked keys during a call and on the keys page, the
    /// push-to-talk key also where the microphone's level shows, and nothing
    /// otherwise.
    fn follow(&mut self, in_call: bool) {
        let picked = self.picked();
        let all = in_call || self.testing;
        let talk = picked.talk.filter(|_| all || self.levels > 0);
        let keys = Watched {
            push_to_talk: if self.testing { picked.talk_key } else { talk },
            mute: picked.mute.filter(|_| all),
            deafen: picked.deafen.filter(|_| all),
        };
        if keys != self.watched {
            self.watched = keys;
            if let Some(global) = &self.global {
                global.watch(keys);
            }
        }
    }

    /// Push-to-talk is the input mode, whatever its key.
    fn talks_by_key(&self) -> bool {
        let voice = self.settings.group(SettingGroup::Voice);
        voice.text(registry::INPUT_MODE) == registry::PUSH_TO_TALK
    }

    /// Whether the push-to-talk key opens and closes the microphone, with
    /// how long it stays open after a release. Without a key that can be
    /// seen it would stay shut for good.
    fn arms(&self, status: &KeysStatus) -> Option<u16> {
        self.picked().talk.filter(|_| status.push_to_talk_works())?;
        let voice = self.settings.group(SettingGroup::Voice);
        Some(u16::try_from(voice.int(registry::PUSH_TO_TALK_RELEASE_MS)).unwrap_or(0))
    }

    /// Whether the operating system's side watches Ctrl+Shift with `key`.
    fn watches(&self, key: KeyCode) -> bool {
        [self.watched.mute, self.watched.deafen].contains(&Some(key))
    }

    /// Whether it sees the same presses of `key` as our window does.
    fn seen_twice(&self, key: KeyCode) -> bool {
        self.watches(key)
            && self
                .global
                .as_ref()
                .is_some_and(|g| g.status().borrow().backend == Backend::Polling)
    }
}

fn in_call(models: &Entity<ViewModels>, cx: &App) -> bool {
    !matches!(models.read(cx).voice.read(cx).status(), CallStatus::Idle)
}

/// Shows the keys page what is down now.
fn show_held(cx: &mut App) {
    let Some(keys) = cx.try_global::<VoiceKeys>() else {
        return;
    };
    let (seen, here, now) = (keys.seen, keys.here, keys.now.clone());
    let held = Held {
        push_to_talk: seen.push_to_talk,
        mute: seen.mute || here.mute,
        deafen: seen.deafen || here.deafen,
    };
    now.update(cx, |now, cx| {
        if std::mem::replace(&mut now.held, held) != held {
            cx.notify();
        }
    });
}

fn follow(cx: &mut App) {
    if let Some(models) = cx.try_global::<VoiceKeys>().map(|k| k.models.clone()) {
        let in_call = in_call(&models, cx);
        cx.global_mut::<VoiceKeys>().follow(in_call);
        arm(cx);
    }
}

/// Puts push-to-talk in use, or out of it. Out of it the sensitivity
/// decides again, as in the current client; a user who picked push-to-talk
/// is told each time it stops working in a call, as their microphone is open
/// against that choice.
fn arm(cx: &mut App) {
    let Some(keys) = cx.try_global::<VoiceKeys>() else {
        return;
    };
    let armed = keys.arms(&keys.now.read(cx).status);
    let failing = keys.talks_by_key() && armed.is_none() && in_call(&keys.models, cx);
    let keys = cx.global_mut::<VoiceKeys>();
    keys.armed = armed.is_some();
    keys.talk.arm(armed);
    let told = std::mem::replace(&mut keys.failing, failing);
    show_talk(cx);
    if failing && !told {
        let toast = Toast::new(ToastKind::Warning, Text::new(Key::TalkNotWorking));
        crate::voice::notices::show_at_call(toast, cx);
    }
}

/// Mutes the microphone or unmutes it, from outside the window.
pub(crate) fn toggle_mute(cx: &mut App) {
    act(Toggle::Mute, cx);
}

/// Deafens or undoes it, from outside the window.
pub(crate) fn toggle_deafen(cx: &mut App) {
    act(Toggle::Deafen, cx);
}

/// A press of one of the keys.
fn toggle(what: Toggle, cx: &mut App) {
    let Some(keys) = cx.try_global::<VoiceKeys>() else {
        return;
    };
    if what == Toggle::Streamer {
        if !keys.picking {
            crate::follow::streamer::toggle(cx);
        }
        return;
    }
    // On the keys page a press outside a call is a test of the key.
    if keys.picking || (keys.testing && !in_call(&keys.models, cx)) {
        return;
    }
    act(what, cx);
}

fn act(what: Toggle, cx: &mut App) {
    let Some(models) = cx.try_global::<VoiceKeys>().map(|k| k.models.clone()) else {
        return;
    };
    let now = Instant::now();
    let controls = models.update(cx, |m, cx| match what {
        Toggle::Mute => m.toggle_mute(now, cx),
        Toggle::Deafen => m.toggle_deafen(now, cx),
        Toggle::Disconnect | Toggle::Streamer => Vec::new(),
    });
    let session = models.read(cx).voice.read(cx).place().map(|p| p.0);
    let keys = cx.global::<VoiceKeys>();
    controls.into_iter().for_each(|c| (keys.send)(c));
    if what == Toggle::Disconnect
        && let Some(session) = session
    {
        (keys.leave)(session);
    }
}

/// Starts the shortcuts of our own windows. Keep what it returns for the
/// app's life.
pub fn start(
    client: ClientHandle,
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> (Task<()>, Subscription) {
    let settings = client.settings();
    let (calls, talk) = (client.clone(), client.clone());
    start_with(
        settings,
        models,
        Box::new(move |control| crate::voice::set_control(&client, control)),
        Box::new(move |session| calls.leave_voice(session)),
        Box::new(move |gate| talk.set_talk(gate)),
        cx,
    )
}

pub(crate) fn start_with(
    settings: Arc<SettingsStore>,
    models: &Entity<ViewModels>,
    send: Send,
    leave: Leave,
    gate: Gate,
    cx: &mut App,
) -> (Task<()>, Subscription) {
    let now = cx.new(|_| KeysNow::default());
    let changes = settings.subscribe(SettingGroup::Voice);
    cx.set_global(VoiceKeys {
        settings,
        models: models.clone(),
        send,
        leave,
        talk: TalkKey::new(gate),
        armed: false,
        failing: false,
        closing: None,
        released: 0,
        global: None,
        watched: Watched::default(),
        down: None,
        testing: false,
        levels: 0,
        picking: false,
        now,
        seen: Held::default(),
        here: Held::default(),
    });
    let voice = models.read(cx).voice.clone();
    let calls = cx.observe(&voice, |_, cx| follow(cx));
    let settings = owncord_bridge::follow(changes, cx, |_, cx| follow(cx));
    (settings, calls)
}

#[cfg(test)]
mod tests;
