//! The keyboard shortcuts for mute and deafen: Ctrl+Shift with the key the
//! user picked (M and D at first), and Ctrl+M and Ctrl+D as second keys.
//!
//! In our own window the shell passes its key presses to [`key_down`].
//! While a call runs, the operating system's side (`global_keys`, D-303)
//! sees the Ctrl+Shift keys too, whatever app is in front. Where it looks at
//! the keyboard, the window leaves those to it, so one press toggles once; a
//! portal keeps the keys it bound from us, so a press that comes here is
//! ours. Outside a call nothing is watched.
//!
//! The push-to-talk key opens and closes the microphone right where its
//! event arrives ([`TalkKey`], D-308): a release that waited for a busy UI
//! thread would go on sending. The UI follows with what it shows. After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/pages/main-page/globalVoiceKeys.ts` and
//! `Client/src/features/settings/GlobalKeybinds.ts`.

use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use feat_settings::{KeysNow, VoiceKeysApi};
use gpui::{App, AppContext as _, Entity, Global, KeyDownEvent, Modifiers, Subscription, Task};
use owncord_bridge::spawn_tokio;
use owncord_client::platform::APP_ID;
use owncord_client::platform::global_keys::{
    Backend, BindError, GlobalKeys, Held, KeyCode, KeyEvent, KeysStatus, ShortcutNames, Watched,
};
use owncord_client::settings::registry;
use owncord_client::types::{CallStatus, SessionId, TalkGate};
use owncord_client::{ClientHandle, SettingGroup, SettingValue, SettingsStore};
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::{Talk, ViewModels, VoiceControl};
use tokio::sync::mpsc;

/// Presses waiting for the UI thread; the toggle budget is two a second.
const PRESSES: usize = 8;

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

/// Where the push-to-talk gate goes; called on any thread, and must not
/// block.
pub(crate) type Gate = Box<dyn Fn(TalkGate) + std::marker::Send + Sync>;

/// The push-to-talk key and the gate it moves. The key's thread writes the
/// presses, the UI thread whether they count; the lock keeps the gate in
/// the order they came.
struct TalkKey {
    state: Mutex<TalkKeyState>,
    gate: Gate,
}

#[derive(Default)]
struct TalkKeyState {
    down: bool,
    /// Push-to-talk is in use, with its release delay; `None` leaves the
    /// microphone to the sensitivity.
    armed: Option<u16>,
    /// What the gate was last told.
    told: TalkGate,
    /// Counts the releases that closed the gate. The UI may see a press and
    /// its release only when both are over.
    releases: u64,
}

impl TalkKey {
    fn new(gate: Gate) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            gate,
        })
    }

    fn change(&self, change: impl FnOnce(&mut TalkKeyState)) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut state);
        let gate = match state.armed {
            None => TalkGate::Off,
            Some(_) if state.down => TalkGate::Held,
            Some(delay_ms) => TalkGate::Released { delay_ms },
        };
        if gate != state.told {
            if state.told == TalkGate::Held && gate != TalkGate::Off {
                state.releases += 1;
            }
            state.told = gate;
            (self.gate)(gate);
        }
    }

    fn key(&self, down: bool) {
        self.change(|s| s.down = down);
    }

    fn arm(&self, armed: Option<u16>) {
        self.change(|s| s.armed = armed);
    }

    /// Whether the gate is held open, and how often a release closed it.
    fn now(&self) -> (bool, u64) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        (state.told == TalkGate::Held, state.releases)
    }
}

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
        crate::voice_notices::show_at_call(toast, cx);
    }
}

/// Shows the call whether push-to-talk keeps the microphone closed.
fn set_talk(talk: Talk, cx: &mut App) {
    let voice = cx.global::<VoiceKeys>().models.read(cx).voice.clone();
    voice.update(cx, |v, cx| {
        if v.set_talk(talk) {
            cx.notify();
        }
    });
}

/// Follows the gate: open at once, closed when the delay of the last release
/// is over, never before the microphone itself.
fn show_talk(cx: &mut App) {
    let keys = cx.global_mut::<VoiceKeys>();
    let (held, releases) = keys.talk.now();
    let again = std::mem::replace(&mut keys.released, releases) != releases;
    if !keys.armed || held {
        let talk = if keys.armed { Talk::Open } else { Talk::Off };
        keys.closing = None;
        return set_talk(talk, cx);
    }
    if keys.closing.is_some() && !again {
        return;
    }
    let delay = keys.settings.group(SettingGroup::Voice);
    let delay = u64::try_from(delay.int(registry::PUSH_TO_TALK_RELEASE_MS)).unwrap_or(0);
    // Only a release waits.
    if delay == 0 || !again {
        return set_talk(Talk::Closed, cx);
    }
    set_talk(Talk::Open, cx);
    let closing = cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(delay))
            .await;
        cx.update(|cx| {
            // The task that runs this: dropped last.
            let spent = cx.global_mut::<VoiceKeys>().closing.take();
            set_talk(Talk::Closed, cx);
            drop(spent);
        });
    });
    cx.global_mut::<VoiceKeys>().closing = Some(closing);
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
            crate::streamer::toggle(cx);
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
    let session = match models.read(cx).voice.read(cx).status() {
        CallStatus::Idle => None,
        CallStatus::Joining { session, .. } => Some(*session),
        CallStatus::Held { owner, .. } => Some(owner.session_id),
    };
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
        Box::new(move |control| match control {
            VoiceControl::Mute(on) => client.set_voice_muted(on),
            VoiceControl::Deafen(on) => client.set_voice_deafened(on),
        }),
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
    let mut changes = settings.subscribe(SettingGroup::Voice);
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
    let settings = cx.spawn(async move |cx| {
        while changes.changed().await.is_ok() {
            cx.update(follow);
        }
    });
    (settings, calls)
}

/// Adds the operating system's side: the shortcuts work while another app
/// is in front. Call it inside the tokio runtime, after [`start`]; keep the
/// task for the app's life.
pub fn start_global(cx: &mut App) -> Task<()> {
    let (tx, mut presses) = mpsc::channel(PRESSES);
    let name = |key| Text::new(key).resolve().to_string();
    let names = ShortcutNames {
        push_to_talk: name(Key::PushToTalk),
        mute: name(Key::Mute),
        deafen: name(Key::Deafen),
    };
    let talk = cx.try_global::<VoiceKeys>().map(|k| Arc::clone(&k.talk));
    let global = GlobalKeys::start(APP_ID, names, move |event| {
        let what = match event {
            KeyEvent::Mute => Toggle::Mute,
            KeyEvent::Deafen => Toggle::Deafen,
            KeyEvent::PushToTalk(down) => {
                if let Some(talk) = &talk {
                    talk.key(down);
                }
                return;
            }
        };
        // Full: the user pressed far over the toggle budget.
        let _ = tx.try_send(what);
    });
    let (mut status, mut held) = (global.status(), global.held());
    if cx.has_global::<VoiceKeys>() {
        let keys = cx.global_mut::<VoiceKeys>();
        global.watch(keys.watched);
        keys.global = Some(Arc::new(global));
    }
    cx.spawn(async move |cx| {
        let statuses = cx.spawn(async move |cx| {
            let mut asked = false;
            loop {
                let now = status.borrow_and_update().clone();
                if now.backend == Backend::Portal && !now.refused && !asked {
                    asked = true;
                    let holds = holds(&now);
                    cx.update(|cx| (!holds).then(|| bind_again(cx)));
                }
                cx.update(|cx| show_status(now, cx));
                if status.changed().await.is_err() {
                    break;
                }
            }
        });
        let lights = cx.spawn(async move |cx| {
            while held.changed().await.is_ok() {
                let seen = *held.borrow_and_update();
                cx.update(|cx| {
                    if cx.has_global::<VoiceKeys>() {
                        see(seen, cx);
                    }
                });
            }
        });
        while let Some(what) = presses.recv().await {
            cx.update(|cx| toggle(what, cx));
        }
        drop((statuses, lights));
    })
}

/// Takes which keys are down, as the operating system's side sees them.
fn see(seen: Held, cx: &mut App) {
    cx.global_mut::<VoiceKeys>().seen = seen;
    show_held(cx);
    show_talk(cx);
}

/// Whether the desktop holds keys of ours.
fn holds(status: &KeysStatus) -> bool {
    status.unnamed || status.triggers != Default::default()
}

fn show_status(status: KeysStatus, cx: &mut App) {
    let Some(now) = cx.try_global::<VoiceKeys>().map(|k| k.now.clone()) else {
        return;
    };
    now.update(cx, |now, cx| {
        if now.status != status {
            now.status = status;
            cx.notify();
        }
    });
    arm(cx);
}

/// The desktop held the keys in an earlier run and lists none now: some
/// want to be asked in each run, and answer without a dialog.
fn bind_again(cx: &mut App) {
    let Some(keys) = cx.try_global::<VoiceKeys>() else {
        return;
    };
    let voice = keys.settings.group(SettingGroup::Voice);
    if !voice.bool(registry::KEYS_BOUND) {
        return;
    }
    let picked = keys.picked();
    let wanted = Watched {
        push_to_talk: picked.talk_key,
        mute: picked.mute,
        deafen: picked.deafen,
    };
    AppVoiceKeys::bind_now(wanted, cx).detach();
}

/// Saves the push-to-talk key of `asked` once the desktop holds it.
fn keep_talk_key(settings: &SettingsStore, asked: Watched, now: &KeysStatus) {
    if let Some(key) = asked.push_to_talk.filter(|_| now.push_to_talk_works()) {
        let code = SettingValue::Int(i64::from(key.vk()));
        settings.set(registry::PUSH_TO_TALK_KEY, code).ok();
    }
}

/// [`VoiceKeysApi`] over the app's keys.
pub(crate) struct AppVoiceKeys(Entity<KeysNow>);

impl AppVoiceKeys {
    /// The keys, once [`start`] ran.
    pub(crate) fn of(cx: &App) -> Option<Rc<dyn VoiceKeysApi>> {
        let now = cx.try_global::<VoiceKeys>()?.now.clone();
        Some(Rc::new(Self(now)))
    }

    /// Binds and remembers whether the desktop holds the keys. A bind the
    /// user cancelled is not asked for again in the next run.
    fn bind_now(wanted: Watched, cx: &mut App) -> Task<Result<KeysStatus, BindError>> {
        let Some((global, settings)) = cx
            .try_global::<VoiceKeys>()
            .and_then(|k| Some((k.global.clone()?, Arc::clone(&k.settings))))
        else {
            return Task::ready(Err(BindError::Unsupported));
        };
        let status = global.status();
        let bound = spawn_tokio(cx, async move { global.bind(wanted).await });
        cx.spawn(async move |_| {
            let bound = bound.await.unwrap_or(Err(BindError::Failed));
            let now = status.borrow().clone();
            let remember = match bound {
                Ok(()) => Some(holds(&now)),
                Err(BindError::Cancelled) if !holds(&now) => Some(false),
                Err(_) => None,
            };
            if let Some(on) = remember {
                settings
                    .set(registry::KEYS_BOUND, SettingValue::Bool(on))
                    .ok();
            }
            bound.map(|()| now)
        })
    }
}

impl VoiceKeysApi for AppVoiceKeys {
    fn now(&self) -> Entity<KeysNow> {
        self.0.clone()
    }

    fn test(&self, on: bool, cx: &mut App) {
        if cx.has_global::<VoiceKeys>() {
            cx.global_mut::<VoiceKeys>().testing = on;
            follow(cx);
        }
    }

    fn show_level(&self, on: bool, cx: &mut App) {
        if cx.has_global::<VoiceKeys>() {
            let keys = cx.global_mut::<VoiceKeys>();
            keys.levels = if on {
                keys.levels + 1
            } else {
                keys.levels.saturating_sub(1)
            };
            follow(cx);
        }
    }

    fn picking(&self, on: bool, cx: &mut App) {
        if cx.has_global::<VoiceKeys>() {
            cx.global_mut::<VoiceKeys>().picking = on;
        }
    }

    fn capture(&self, cx: &mut App) -> Option<Task<Option<KeyCode>>> {
        let global = cx.try_global::<VoiceKeys>()?.global.clone()?;
        let key = global.capture()?;
        Some(
            cx.background_executor()
                .spawn(async move { key.await.ok() }),
        )
    }

    fn bind(&self, keys: Watched, cx: &mut App) -> Task<Result<KeysStatus, BindError>> {
        // The desktop's dialog outlives the page, and so does its outcome.
        let settings = (cx.try_global::<VoiceKeys>()).map(|k| Arc::clone(&k.settings));
        let bound = Self::bind_now(keys, cx);
        let (tx, rx) = tokio::sync::oneshot::channel();
        cx.background_executor()
            .spawn(async move {
                let bound = bound.await;
                if let (Some(settings), Ok(now)) = (settings, &bound) {
                    keep_talk_key(&settings, keys, now);
                }
                let _ = tx.send(bound);
            })
            .detach();
        cx.background_executor()
            .spawn(async move { rx.await.unwrap_or(Err(BindError::Failed)) })
    }

    fn configure(&self, cx: &mut App) -> Task<Result<(), BindError>> {
        let Some(global) = cx.try_global::<VoiceKeys>().and_then(|k| k.global.clone()) else {
            return Task::ready(Err(BindError::Unsupported));
        };
        let opened = spawn_tokio(cx, async move { global.configure().await });
        cx.background_executor()
            .spawn(async move { opened.await.unwrap_or(Err(BindError::Failed)) })
    }
}

/// A key press in our window, before the focused control gets it. Returns
/// whether it was one of these shortcuts; a held key counts once.
pub fn key_down(event: &KeyDownEvent, cx: &mut App) -> bool {
    let m = event.keystroke.modifiers;
    if !m.control || m.alt || m.platform || m.function {
        return false;
    }
    let Some(keys) = cx.try_global::<VoiceKeys>() else {
        return false;
    };
    let name = event.keystroke.key.as_str();
    let (what, leave) = if m.shift {
        let Some(key) = KeyCode::from_key_name(name) else {
            return false;
        };
        let picked = keys.picked();
        let twice = keys.seen_twice(key);
        let key = Some(key);
        if key == picked.mute {
            (Toggle::Mute, twice)
        } else if key == picked.deafen {
            (Toggle::Deafen, twice)
        } else if key == picked.disconnect {
            (Toggle::Disconnect, false)
        } else if key == picked.streamer {
            (Toggle::Streamer, false)
        } else {
            return false;
        }
    } else {
        match name {
            "m" => (Toggle::Mute, false),
            "d" => (Toggle::Deafen, false),
            _ => return false,
        }
    };
    let keys = cx.global_mut::<VoiceKeys>();
    let held = keys.down.as_deref() == Some(name) || event.is_held;
    keys.down = Some(name.to_owned());
    keys.here = Held {
        push_to_talk: false,
        mute: what == Toggle::Mute,
        deafen: what == Toggle::Deafen,
    };
    show_held(cx);
    if !leave && !held {
        toggle(what, cx);
    }
    true
}

/// A key went up in our window, or `None`: whatever was down may have gone
/// up unseen (the window lost the focus).
pub fn key_up(key: Option<&str>, cx: &mut App) {
    if cx
        .try_global::<VoiceKeys>()
        .is_some_and(|k| k.down.is_some() && key.is_none_or(|key| k.down.as_deref() == Some(key)))
    {
        let keys = cx.global_mut::<VoiceKeys>();
        keys.down = None;
        keys.here = Held::default();
        show_held(cx);
    }
}

/// The modifiers changed: every shortcut needs Ctrl, so without it none is
/// down.
pub fn modifiers_changed(now: Modifiers, cx: &mut App) {
    if !now.control {
        key_up(None, cx);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Keystroke, TestAppContext};
    use owncord_client::SettingValue;
    use owncord_client::types::{ChannelId, SessionId};
    use owncord_ui::toast::Toasts;
    use owncord_viewmodel::TimeZone;

    use super::*;

    type Sent = Rc<RefCell<Vec<VoiceControl>>>;
    type Gates = Arc<Mutex<Vec<TalkGate>>>;

    fn joining() -> CallStatus {
        CallStatus::Joining {
            session: SessionId::new(1).unwrap(),
            channel: ChannelId::new(2).unwrap(),
            moved: false,
            resumes: Default::default(),
        }
    }

    fn started(cx: &mut TestAppContext) -> (Entity<ViewModels>, Arc<SettingsStore>, Sent) {
        let (models, store, sent, _) = started_gated(cx);
        (models, store, sent)
    }

    fn started_gated(
        cx: &mut TestAppContext,
    ) -> (Entity<ViewModels>, Arc<SettingsStore>, Sent, Gates) {
        let gates = Gates::default();
        let gated = Arc::clone(&gates);
        let store = Arc::new(SettingsStore::new());
        let sent = Sent::default();
        let (st, out) = (Arc::clone(&store), Rc::clone(&sent));
        let models = cx.update(|cx| {
            let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            let (task, calls) = start_with(
                st,
                &models,
                Box::new(move |c| out.borrow_mut().push(c)),
                Box::new(|_| {}),
                Box::new(move |g| gated.lock().unwrap().push(g)),
                cx,
            );
            task.detach();
            calls.detach();
            models
        });
        (models, store, sent, gates)
    }

    fn polling() -> KeysStatus {
        KeysStatus {
            backend: Backend::Polling,
            ..KeysStatus::default()
        }
    }

    /// The key goes down or up, as the operating system's side says it: on
    /// its own thread first, then to the UI.
    fn key(down: bool, cx: &mut TestAppContext) {
        let talk = cx.update(|cx| Arc::clone(&cx.global::<VoiceKeys>().talk));
        std::thread::spawn(move || talk.key(down)).join().unwrap();
        cx.update(|cx| {
            see(
                Held {
                    push_to_talk: down,
                    ..Held::default()
                },
                cx,
            );
        });
        cx.run_until_parked();
    }

    fn push_to_talk(store: &SettingsStore, on: bool) {
        let mode = if on {
            registry::PUSH_TO_TALK
        } else {
            registry::VOICE_ACTIVITY
        };
        store
            .set(registry::INPUT_MODE, SettingValue::Text(mode.into()))
            .unwrap();
    }

    fn press(key: &'static str, held: bool, cx: &mut TestAppContext) -> bool {
        let event = KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held: held,
            prefer_character_input: false,
        };
        cx.update(|cx| key_down(&event, cx))
    }

    #[gpui::test]
    fn the_picked_keys_and_the_second_keys_toggle_once_per_press(cx: &mut TestAppContext) {
        let (_, store, sent) = started(cx);
        assert!(press("ctrl-shift-m", false, cx));
        assert!(press("ctrl-shift-m", true, cx), "held: taken, not toggled");
        // X11 does not say that it is held.
        assert!(press("ctrl-shift-m", false, cx));
        assert_eq!(*sent.borrow(), [VoiceControl::Mute(true)]);
        cx.update(|cx| key_up(Some("m"), cx));
        assert!(press("ctrl-m", false, cx));
        assert_eq!(sent.borrow().last(), Some(&VoiceControl::Mute(false)));
        sent.borrow_mut().clear();

        store
            .set(registry::DEAFEN_KEY, SettingValue::Int(0x77))
            .unwrap();
        for other in ["ctrl-shift-d", "ctrl-alt-m", "shift-m", "ctrl-k"] {
            assert!(!press(other, false, cx), "{other}");
        }
        assert!(sent.borrow().is_empty());
    }

    /// Edge case: a saved code that names no key (an edited file) leaves
    /// that shortcut without a key and the other one working.
    #[gpui::test]
    fn an_unusable_saved_key_is_no_key(cx: &mut TestAppContext) {
        let (_, store, _) = started(cx);
        store
            .set(registry::MUTE_KEY, SettingValue::Int(0x1B))
            .unwrap();
        assert!(!press("ctrl-shift-m", false, cx));
        assert!(press("ctrl-shift-d", false, cx));
    }

    /// Edge case: both shortcuts on one key.
    #[gpui::test]
    fn one_key_for_both_only_mutes(cx: &mut TestAppContext) {
        let (_, store, sent) = started(cx);
        store
            .set(registry::DEAFEN_KEY, SettingValue::Int(0x4D))
            .unwrap();
        let picked = cx.update(|cx| cx.global::<VoiceKeys>().picked());
        assert_eq!(
            (picked.mute, picked.deafen),
            (KeyCode::shortcut(0x4D), None)
        );
        assert!(press("ctrl-shift-m", false, cx));
        assert_eq!(*sent.borrow(), [VoiceControl::Mute(true)]);
    }

    /// On the keys page a press outside a call only lights up, and while a
    /// key is being picked none does anything; in a call the keys work.
    #[gpui::test]
    fn the_keys_page_tests_a_key_without_using_it(cx: &mut TestAppContext) {
        let (models, _, sent) = started(cx);
        let api = cx.update(|cx| AppVoiceKeys::of(cx).unwrap());
        let held = |cx: &mut TestAppContext| cx.update(|cx| api.now().read(cx).held);
        cx.update(|cx| api.test(true, cx));
        assert!(press("ctrl-shift-m", false, cx));
        assert!(held(cx).mute);
        cx.update(|cx| key_up(Some("m"), cx));
        assert_eq!(held(cx), Held::default());
        assert!(sent.borrow().is_empty(), "a test");

        models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
        cx.update(|cx| api.picking(true, cx));
        cx.update(|cx| toggle(Toggle::Mute, cx));
        assert!(sent.borrow().is_empty(), "being picked");
        cx.update(|cx| api.picking(false, cx));
        press("ctrl-shift-m", false, cx);
        assert_eq!(*sent.borrow(), [VoiceControl::Mute(true)]);
    }

    #[gpui::test]
    fn push_to_talk_is_watched_in_its_mode_and_on_the_keys_page(cx: &mut TestAppContext) {
        let (models, store, _) = started(cx);
        store
            .set(registry::PUSH_TO_TALK_KEY, SettingValue::Int(0x05))
            .unwrap();
        cx.run_until_parked();
        let talk =
            |cx: &mut TestAppContext| cx.update(|cx| cx.global::<VoiceKeys>().watched.push_to_talk);
        let api = cx.update(|cx| AppVoiceKeys::of(cx).unwrap());
        cx.update(|cx| api.test(true, cx));
        assert_eq!(talk(cx), KeyCode::push_to_talk(5));
        cx.update(|cx| api.test(false, cx));
        models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
        cx.run_until_parked();
        assert_eq!(talk(cx), None, "voice activity");
        store
            .set(
                registry::INPUT_MODE,
                SettingValue::Text(registry::PUSH_TO_TALK.into()),
            )
            .unwrap();
        cx.run_until_parked();
        assert_eq!(talk(cx), KeyCode::push_to_talk(5));
    }

    /// The level bar in the settings shows what the key does. The shortcuts
    /// stay with our window there.
    #[gpui::test]
    fn push_to_talk_is_watched_where_the_level_shows(cx: &mut TestAppContext) {
        let (_, store, _) = started(cx);
        store
            .set(registry::PUSH_TO_TALK_KEY, SettingValue::Int(0x05))
            .unwrap();
        cx.run_until_parked();
        let watched = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<VoiceKeys>().watched);
        let api = cx.update(|cx| AppVoiceKeys::of(cx).unwrap());
        cx.update(|cx| api.show_level(true, cx));
        assert_eq!(watched(cx), Watched::default(), "voice activity");
        push_to_talk(&store, true);
        cx.run_until_parked();
        let talk = Watched {
            push_to_talk: KeyCode::push_to_talk(5),
            ..Watched::default()
        };
        assert_eq!(watched(cx), talk);
        let mute = KeyCode::shortcut(0x4D).unwrap();
        assert!(!cx.update(|cx| cx.global::<VoiceKeys>().watches(mute)));
        // Another place shows it before the first one is gone.
        cx.update(|cx| {
            api.show_level(true, cx);
            api.show_level(false, cx);
        });
        assert_eq!(watched(cx), talk);
        cx.update(|cx| api.show_level(false, cx));
        assert_eq!(watched(cx), Watched::default());
    }

    /// Edge case: the desktop bound the other keys only.
    #[test]
    fn a_push_to_talk_key_is_saved_once_the_desktop_holds_it() {
        let store = SettingsStore::new();
        let saved = || store.get(registry::PUSH_TO_TALK_KEY);
        let before = saved();
        let asked = Watched {
            push_to_talk: KeyCode::push_to_talk(0x7C),
            ..Watched::default()
        };
        let mut now = KeysStatus {
            backend: Backend::Portal,
            ..KeysStatus::default()
        };
        keep_talk_key(&store, asked, &now);
        assert_eq!(saved(), before);
        now.triggers.push_to_talk = Some("F13".into());
        keep_talk_key(&store, asked, &now);
        assert_eq!(saved(), Some(SettingValue::Int(0x7C)));
    }

    #[gpui::test]
    fn the_push_to_talk_key_opens_and_closes_the_microphone(cx: &mut TestAppContext) {
        let (models, store, _, gates) = started_gated(cx);
        let took = || std::mem::take(&mut *gates.lock().unwrap());
        let shown = |cx: &mut TestAppContext| models.read_with(cx, |m, cx| m.voice.read(cx).talk());
        store
            .set(registry::PUSH_TO_TALK_KEY, SettingValue::Int(0x05))
            .unwrap();
        store
            .set(registry::PUSH_TO_TALK_RELEASE_MS, SettingValue::Int(200))
            .unwrap();
        cx.update(|cx| show_status(polling(), cx));
        cx.run_until_parked();
        key(true, cx);
        key(false, cx);
        assert!(took().is_empty(), "voice activity: the key does nothing");
        assert_eq!(shown(cx), Talk::Off);

        push_to_talk(&store, true);
        cx.run_until_parked();
        let up = TalkGate::Released { delay_ms: 200 };
        assert_eq!((took(), shown(cx)), (vec![up], Talk::Closed));
        models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
        cx.run_until_parked();
        assert!(took().is_empty(), "a call starts with the gate it has");
        key(true, cx);
        assert_eq!((took(), shown(cx)), (vec![TalkGate::Held], Talk::Open));
        key(false, cx);
        assert_eq!((took(), shown(cx)), (vec![up], Talk::Open), "its tail");
        cx.executor().advance_clock(Duration::from_millis(210));
        cx.run_until_parked();
        assert_eq!(shown(cx), Talk::Closed);
        // A press within the tail keeps it open.
        key(true, cx);
        key(false, cx);
        key(true, cx);
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        assert_eq!(shown(cx), Talk::Open);
        took();
        push_to_talk(&store, false);
        cx.run_until_parked();
        assert_eq!((took(), shown(cx)), (vec![TalkGate::Off], Talk::Off));
    }

    /// Edge case: the UI is busy during a whole press, and hears of it only
    /// after the release; and a second one ends while the first still waits.
    #[gpui::test]
    fn a_press_the_ui_missed_is_shown_as_long_as_the_microphone_is_open(cx: &mut TestAppContext) {
        let (models, store, ..) = started_gated(cx);
        let shown = |cx: &mut TestAppContext| models.read_with(cx, |m, cx| m.voice.read(cx).talk());
        let tap = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let talk = Arc::clone(&cx.global::<VoiceKeys>().talk);
                talk.key(true);
                talk.key(false);
                see(Held::default(), cx);
            });
        };
        let later = |ms, cx: &mut TestAppContext| {
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
        };
        for (key, to) in [
            (registry::PUSH_TO_TALK_KEY, 0x05),
            (registry::PUSH_TO_TALK_RELEASE_MS, 200),
        ] {
            store.set(key, SettingValue::Int(to)).unwrap();
        }
        push_to_talk(&store, true);
        cx.update(|cx| show_status(polling(), cx));
        cx.run_until_parked();
        assert_eq!(shown(cx), Talk::Closed);
        tap(cx);
        assert_eq!(shown(cx), Talk::Open);
        later(150, cx);
        tap(cx);
        later(150, cx);
        assert_eq!(shown(cx), Talk::Open, "the delay of the second release");
        later(60, cx);
        assert_eq!(shown(cx), Talk::Closed);
    }

    /// Edge case: the operating system's side goes away while the
    /// microphone waits for the key, and comes back.
    #[gpui::test]
    fn a_key_nobody_can_see_does_not_keep_the_microphone_shut(cx: &mut TestAppContext) {
        let (models, store, _, gates) = started_gated(cx);
        let took = || std::mem::take(&mut *gates.lock().unwrap());
        let failing = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<VoiceKeys>().failing);
        cx.update(|cx| show_status(polling(), cx));
        push_to_talk(&store, true);
        cx.run_until_parked();
        assert!(took().is_empty(), "no key is picked");
        assert!(!failing(cx), "no call");
        models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
        cx.run_until_parked();
        assert!(failing(cx), "the user is told");
        store
            .set(registry::PUSH_TO_TALK_KEY, SettingValue::Int(0x05))
            .unwrap();
        cx.run_until_parked();
        let up = TalkGate::Released { delay_ms: 20 };
        assert_eq!(took(), [up]);
        assert!(!failing(cx));
        cx.update(|cx| show_status(KeysStatus::default(), cx));
        assert_eq!(took(), [TalkGate::Off]);
        assert!(failing(cx));
        cx.update(|cx| show_status(polling(), cx));
        assert_eq!(took(), [up]);
    }

    #[gpui::test]
    fn the_disconnect_key_leaves_the_call(cx: &mut TestAppContext) {
        let store = Arc::new(SettingsStore::new());
        let left = Rc::new(RefCell::new(Vec::new()));
        let (st, out) = (Arc::clone(&store), Rc::clone(&left));
        let models = cx.update(|cx| {
            let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            let leave = Box::new(move |s| out.borrow_mut().push(s));
            let (task, calls) =
                start_with(st, &models, Box::new(|_| {}), leave, Box::new(|_| {}), cx);
            task.detach();
            calls.detach();
            models
        });
        assert!(!press("ctrl-shift-l", false, cx), "no key at first");
        store
            .set(registry::DISCONNECT_KEY, SettingValue::Int(0x4C))
            .unwrap();
        assert!(press("ctrl-shift-l", false, cx));
        assert!(left.borrow().is_empty(), "no call");
        cx.update(|cx| key_up(None, cx));
        models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
        press("ctrl-shift-l", false, cx);
        assert_eq!(*left.borrow(), [SessionId::new(1).unwrap()]);
    }

    /// The call is in a window of its own: that is where the user looks.
    #[gpui::test]
    fn the_calls_own_window_says_that_push_to_talk_stopped(cx: &mut TestAppContext) {
        let (models, store, _) = started(cx);
        let call = cx.update(|cx| Toasts::of_call(gpui::px(0.), cx));
        push_to_talk(&store, true);
        models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
        cx.run_until_parked();
        let text = Text::new(Key::TalkNotWorking).resolve();
        let said: Vec<_> = call.read_with(cx, |t, _| {
            t.shown().iter().map(|t| t.message.to_string()).collect()
        });
        assert_eq!(said, [text.to_string()]);
        assert_eq!(cx.update(|cx| owncord_ui::toast::shown(cx).len()), 0);
    }

    /// Edge case: the key goes up where our window cannot see it.
    #[gpui::test]
    fn a_missed_key_up_does_not_block_the_next_press(cx: &mut TestAppContext) {
        let (_, _, sent) = started(cx);
        press("ctrl-m", false, cx);
        cx.update(|cx| modifiers_changed(Modifiers::control(), cx));
        press("ctrl-m", false, cx);
        assert_eq!(sent.borrow().len(), 1, "still down");
        cx.update(|cx| modifiers_changed(Modifiers::none(), cx));
        press("ctrl-m", false, cx);
        assert_eq!(sent.borrow().len(), 2);
    }

    #[gpui::test]
    fn keys_are_watched_during_a_call_only(cx: &mut TestAppContext) {
        let (models, store, _) = started(cx);
        let watched = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<VoiceKeys>().watched);
        let status = |status: CallStatus, cx: &mut TestAppContext| {
            models.update(cx, |m, cx| m.set_call_status(status, Instant::now(), cx));
            cx.run_until_parked();
        };
        assert_eq!(watched(cx), Watched::default());
        status(
            CallStatus::Joining {
                session: SessionId::new(1).unwrap(),
                channel: ChannelId::new(2).unwrap(),
                moved: false,
                resumes: Default::default(),
            },
            cx,
        );
        assert_eq!(watched(cx).mute, KeyCode::shortcut(0x4D));
        store
            .set(registry::MUTE_KEY, SettingValue::Int(0x71))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(watched(cx).mute, KeyCode::shortcut(0x71));
        status(CallStatus::Idle, cx);
        assert_eq!(watched(cx), Watched::default());
    }
}
