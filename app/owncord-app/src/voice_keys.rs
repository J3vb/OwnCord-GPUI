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

use std::sync::Arc;
use std::time::Instant;

use gpui::{App, Entity, Global, KeyDownEvent, Modifiers, Subscription, Task};
use owncord_client::platform::APP_ID;
use owncord_client::platform::global_keys::{
    Backend, GlobalKeys, KeyCode, KeyEvent, ShortcutNames, Watched,
};
use owncord_client::settings::registry;
use owncord_client::types::CallStatus;
use owncord_client::{ClientHandle, SettingGroup, SettingsStore};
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
}

/// Where the user's own mute and deafen go; the client outside tests.
pub(crate) type Send = Box<dyn Fn(VoiceControl)>;

struct VoiceKeys {
    settings: Arc<SettingsStore>,
    models: Entity<ViewModels>,
    send: Send,
    /// The operating system's side, in a real run.
    global: Option<GlobalKeys>,
    /// What it was last told to watch.
    watched: Watched,
    /// The key of the last shortcut, while it is down in our window: X11
    /// sends a held key as new presses (G-661).
    down: Option<String>,
}

impl Global for VoiceKeys {}

impl VoiceKeys {
    /// The keys that go with Ctrl+Shift: mute and deafen. A saved code that
    /// names no usable key is no key.
    fn picked(&self) -> (Option<KeyCode>, Option<KeyCode>) {
        let voice = self.settings.group(SettingGroup::Voice);
        let key = |name| {
            i32::try_from(voice.int(name))
                .ok()
                .and_then(KeyCode::shortcut)
        };
        let mute = key(registry::MUTE_KEY);
        // The same key for both only mutes: doing both would undo itself.
        let deafen = key(registry::DEAFEN_KEY).filter(|k| Some(*k) != mute);
        (mute, deafen)
    }

    /// Watches the picked keys during a call and nothing outside one.
    fn follow(&mut self, in_call: bool) {
        let (mute, deafen) = self.picked();
        let keys = if in_call {
            Watched {
                push_to_talk: None,
                mute,
                deafen,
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

fn follow(cx: &mut App) {
    if let Some(models) = cx.try_global::<VoiceKeys>().map(|k| k.models.clone()) {
        let in_call = in_call(&models, cx);
        cx.global_mut::<VoiceKeys>().follow(in_call);
    }
}

fn toggle(what: Toggle, cx: &mut App) {
    let Some(models) = cx.try_global::<VoiceKeys>().map(|k| k.models.clone()) else {
        return;
    };
    let now = Instant::now();
    let controls = models.update(cx, |m, cx| match what {
        Toggle::Mute => m.toggle_mute(now, cx),
        Toggle::Deafen => m.toggle_deafen(now, cx),
    });
    let keys = cx.global::<VoiceKeys>();
    controls.into_iter().for_each(|c| (keys.send)(c));
}

/// Starts the shortcuts of our own windows. Keep what it returns for the
/// app's life.
pub fn start(
    client: ClientHandle,
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> (Task<()>, Subscription) {
    let settings = client.settings();
    start_with(
        settings,
        models,
        Box::new(move |control| match control {
            VoiceControl::Mute(on) => client.set_voice_muted(on),
            VoiceControl::Deafen(on) => client.set_voice_deafened(on),
        }),
        cx,
    )
}

pub(crate) fn start_with(
    settings: Arc<SettingsStore>,
    models: &Entity<ViewModels>,
    send: Send,
    cx: &mut App,
) -> (Task<()>, Subscription) {
    let mut changes = settings.subscribe(SettingGroup::Voice);
    cx.set_global(VoiceKeys {
        settings,
        models: models.clone(),
        send,
        global: None,
        watched: Watched::default(),
        down: None,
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
    if cx.has_global::<VoiceKeys>() {
        let keys = cx.global_mut::<VoiceKeys>();
        global.watch(keys.watched);
        keys.global = Some(global);
    }
    cx.spawn(async move |cx| {
        while let Some(what) = presses.recv().await {
            cx.update(|cx| toggle(what, cx));
        }
    })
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
        let what = match keys.picked() {
            (Some(mute), _) if key == mute => Toggle::Mute,
            (_, Some(deafen)) if key == deafen => Toggle::Deafen,
            _ => return false,
        };
        (what, keys.seen_twice())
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
        cx.global_mut::<VoiceKeys>().down = None;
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

    use gpui::{AppContext as _, Keystroke, TestAppContext};
    use owncord_client::SettingValue;
    use owncord_client::types::{ChannelId, SessionId};
    use owncord_viewmodel::TimeZone;

    use super::*;

    type Sent = Rc<RefCell<Vec<VoiceControl>>>;

    fn started(cx: &mut TestAppContext) -> (Entity<ViewModels>, Arc<SettingsStore>, Sent) {
        let store = Arc::new(SettingsStore::new());
        let sent = Sent::default();
        let (st, out) = (Arc::clone(&store), Rc::clone(&sent));
        let models = cx.update(|cx| {
            let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            let (task, calls) =
                start_with(st, &models, Box::new(move |c| out.borrow_mut().push(c)), cx);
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
        assert_eq!(picked, (KeyCode::shortcut(0x4D), None));
        assert!(press("ctrl-shift-m", false, cx));
        assert_eq!(*sent.borrow(), [VoiceControl::Mute(true)]);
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
