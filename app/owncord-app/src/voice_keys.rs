//! The keyboard shortcuts for mute and deafen: Ctrl+Shift with the key the
//! user picked (M and D at first), and Ctrl+M and Ctrl+D as second keys.
//!
//! In our own window the shell passes its key presses to [`key_down`].
//! While a call runs, the operating system's side (`global_keys`, D-303)
//! sees the Ctrl+Shift keys too, whatever app is in front. Where it looks at
//! the keyboard, the window leaves those to it, so one press toggles once; a
//! portal keeps the keys it bound from us, so a press that comes here is
//! ours. Outside a call nothing is watched. After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/pages/main-page/globalVoiceKeys.ts` and
//! `Client/src/features/settings/GlobalKeybinds.ts`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use feat_settings::{KeysNow, VoiceKeysApi};
use gpui::{App, AppContext as _, Entity, Global, KeyDownEvent, Modifiers, Subscription, Task};
use owncord_bridge::spawn_tokio;
use owncord_client::platform::APP_ID;
use owncord_client::platform::global_keys::{
    Backend, BindError, GlobalKeys, Held, KeyCode, KeyEvent, KeysStatus, ShortcutNames, Watched,
};
use owncord_client::settings::registry;
use owncord_client::types::{CallStatus, SessionId};
use owncord_client::{ClientHandle, SettingGroup, SettingValue, SettingsStore};
use owncord_ui::{Key, Text};
use owncord_viewmodel::{ViewModels, VoiceControl};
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
    /// The operating system's side, in a real run.
    global: Option<Arc<GlobalKeys>>,
    /// What it was last told to watch.
    watched: Watched,
    /// The key of the last shortcut, while it is down in our window: X11
    /// sends a held key as new presses (G-661).
    down: Option<String>,
    /// The keys page shows: the keys are watched outside a call too.
    testing: bool,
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
        let talk_key = code(registry::PUSH_TO_TALK_KEY).and_then(KeyCode::push_to_talk);
        Picked {
            talk: talk_key.filter(|_| voice.text(registry::INPUT_MODE) == registry::PUSH_TO_TALK),
            talk_key,
            mute,
            deafen,
            disconnect: key(registry::DISCONNECT_KEY)
                .filter(|k| Some(*k) != mute && Some(*k) != deafen),
        }
    }

    /// Watches the picked keys during a call and on the keys page, and
    /// nothing otherwise.
    fn follow(&mut self, in_call: bool) {
        let picked = self.picked();
        let keys = if in_call || self.testing {
            Watched {
                push_to_talk: if self.testing {
                    picked.talk_key
                } else {
                    picked.talk
                },
                mute: picked.mute,
                deafen: picked.deafen,
            }
        } else {
            Watched::default()
        };
        if keys != self.watched {
            self.watched = keys;
            if let Some(global) = &self.global {
                global.watch(keys);
            }
        }
    }

    /// Whether the operating system's side sees the same Ctrl+Shift presses
    /// as our window does.
    fn seen_twice(&self) -> bool {
        self.watched != Watched::default()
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
    }
}

fn toggle(what: Toggle, cx: &mut App) {
    let Some(keys) = cx.try_global::<VoiceKeys>() else {
        return;
    };
    let (models, testing) = (keys.models.clone(), keys.testing);
    // On the keys page a press outside a call is a test of the key.
    if keys.picking || (testing && !in_call(&models, cx)) {
        return;
    }
    let now = Instant::now();
    let controls = models.update(cx, |m, cx| match what {
        Toggle::Mute => m.toggle_mute(now, cx),
        Toggle::Deafen => m.toggle_deafen(now, cx),
        Toggle::Disconnect => Vec::new(),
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
    let calls = client.clone();
    start_with(
        settings,
        models,
        Box::new(move |control| match control {
            VoiceControl::Mute(on) => client.set_voice_muted(on),
            VoiceControl::Deafen(on) => client.set_voice_deafened(on),
        }),
        Box::new(move |session| calls.leave_voice(session)),
        cx,
    )
}

pub(crate) fn start_with(
    settings: Arc<SettingsStore>,
    models: &Entity<ViewModels>,
    send: Send,
    leave: Leave,
    cx: &mut App,
) -> (Task<()>, Subscription) {
    let now = cx.new(|_| KeysNow::default());
    let mut changes = settings.subscribe(SettingGroup::Voice);
    cx.set_global(VoiceKeys {
        settings,
        models: models.clone(),
        send,
        leave,
        global: None,
        watched: Watched::default(),
        down: None,
        testing: false,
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
    let global = GlobalKeys::start(APP_ID, names, move |event| {
        let what = match event {
            KeyEvent::Mute => Toggle::Mute,
            KeyEvent::Deafen => Toggle::Deafen,
            KeyEvent::PushToTalk(_) => return,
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
                        cx.global_mut::<VoiceKeys>().seen = seen;
                        show_held(cx);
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
        let bound = Self::bind_now(keys, cx);
        let (tx, rx) = tokio::sync::oneshot::channel();
        cx.background_executor()
            .spawn(async move {
                let _ = tx.send(bound.await);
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
        let key = Some(key);
        if key == picked.mute {
            (Toggle::Mute, keys.seen_twice())
        } else if key == picked.deafen {
            (Toggle::Deafen, keys.seen_twice())
        } else if key == picked.disconnect {
            (Toggle::Disconnect, false)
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
    use owncord_viewmodel::TimeZone;

    use super::*;

    type Sent = Rc<RefCell<Vec<VoiceControl>>>;

    fn joining() -> CallStatus {
        CallStatus::Joining {
            session: SessionId::new(1).unwrap(),
            channel: ChannelId::new(2).unwrap(),
            moved: false,
        }
    }

    fn started(cx: &mut TestAppContext) -> (Entity<ViewModels>, Arc<SettingsStore>, Sent) {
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
                cx,
            );
            task.detach();
            calls.detach();
            models
        });
        (models, store, sent)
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

    #[gpui::test]
    fn the_disconnect_key_leaves_the_call(cx: &mut TestAppContext) {
        let store = Arc::new(SettingsStore::new());
        let left = Rc::new(RefCell::new(Vec::new()));
        let (st, out) = (Arc::clone(&store), Rc::clone(&left));
        let models = cx.update(|cx| {
            let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            let leave = Box::new(move |s| out.borrow_mut().push(s));
            let (task, calls) = start_with(st, &models, Box::new(|_| {}), leave, cx);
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
