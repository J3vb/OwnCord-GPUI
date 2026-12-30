//! The Keybinds page (UI-215), as the current client draws it: push-to-talk,
//! every key the user can pick, the global mute and deafen shortcuts and the
//! fixed shortcuts. The rows are [`crate::keybinds::GROUPS`]; which keys are
//! refused is [`owncord_client::keybinds`]. After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/settings/KeybindsTab.ts`, `KeybindsGlobalRows.ts`,
//! `KeybindsPortal.ts`, `pttControls.ts` and `comboCapture.ts`.

use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, SharedString, Subscription, Task, Window,
};
use owncord_client::SettingValue;
use owncord_client::keybinds::Keys;
use owncord_client::platform::global_keys::{
    Backend, BindError, Held, KeyCode, KeysStatus, Watched,
};
use owncord_client::settings::registry;
use owncord_ui::{Key, SliderField};

mod page;
mod pick;
mod rows;
mod slot;

pub(crate) use slot::{Slot, named};

use crate::SettingsActions;
use crate::pages::Setting;

/// One step of the release slider, ms.
const RELEASE_STEP: i64 = 10;

/// What the voice keys can do now and which of them are down.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeysNow {
    /// How the operating system's side delivers them.
    pub status: KeysStatus,
    /// The keys that are down.
    pub held: Held,
}

/// The app's voice keys, as this page needs them.
pub trait VoiceKeysApi: 'static {
    /// What they can do now; the entity says every change.
    fn now(&self) -> Entity<KeysNow>;

    /// While `on`, the keys are watched outside a call too, and there a
    /// press only lights up.
    fn test(&self, on: bool, cx: &mut App);

    /// The level of the microphone shows (`on`) or no longer: with
    /// push-to-talk its key is watched meanwhile, outside a call too. Each
    /// place that shows it says so once, and once that it is gone.
    fn show_level(&self, on: bool, cx: &mut App);

    /// While `on`, a key is being picked: no press toggles anything.
    fn picking(&self, on: bool, cx: &mut App);

    /// Waits for a key that can be the push-to-talk key, in any app; `None`
    /// where keys cannot be read. Dropping the task ends it.
    fn capture(&self, cx: &mut App) -> Option<Task<Option<KeyCode>>>;

    /// Portal: asks the desktop to bind `keys`; answers with what it holds.
    /// Saves the push-to-talk key once the desktop holds it, also when the
    /// returned task was dropped: the desktop's dialog can outlive the page.
    fn bind(&self, keys: Watched, cx: &mut App) -> Task<Result<KeysStatus, BindError>>;

    /// Portal: opens the desktop's own shortcut settings.
    fn configure(&self, cx: &mut App) -> Task<Result<(), BindError>>;
}

/// A key being picked. Dropping it ends that.
struct Picking {
    slot: Slot,
    /// The desktop's dialog has it now.
    asked: bool,
    _keys: Option<Subscription>,
    _waits: Vec<Task<()>>,
}

const fn set(key: &'static str, label: Key) -> Setting {
    Setting::new(key, label)
}

/// The settings of this page, with their labels: the search matches them.
pub const SETTINGS: &[Setting] = &[
    set(registry::PUSH_TO_TALK_KEY, Key::VoiceKeyTalk),
    set(registry::PUSH_TO_TALK_RELEASE_MS, Key::KeybindsReleaseDelay),
    set(registry::SEARCH_KEY, Key::KeybindsSearchMessages),
    set(registry::CAMERA_KEY, Key::KeybindsToggleCamera),
    set(registry::SCREEN_SHARE_KEY, Key::KeybindsToggleScreenShare),
    set(registry::DISCONNECT_KEY, Key::KeybindsDisconnect),
    set(registry::STREAMER_KEY, Key::StreamerKey),
    set(registry::MUTE_KEY, Key::KeybindsToggleMute),
    set(registry::DEAFEN_KEY, Key::KeybindsToggleDeafen),
    set(registry::UPLOAD_KEY, Key::KeybindsAttachFiles),
    set(registry::EMOJI_KEY, Key::KeybindsEmoji),
    set(registry::GIF_KEY, Key::KeybindsGifPicker),
];

/// Its headings and notes, matched too.
pub const TEXTS: &[Key] = &[
    Key::KeybindsVoiceInput,
    Key::KeybindsTalkHint,
    Key::KeybindsTalkModeOff,
    Key::KeybindsVoiceHint,
    Key::KeybindsLayoutNote,
    Key::KeybindsGlobal,
    Key::KeybindsGlobalHint,
    Key::KeybindsFormatHint,
    Key::KeybindsResetAll,
];

/// The keys as they are saved, and the desktop's side of them.
pub(crate) fn current(actions: &dyn SettingsActions, cx: &mut App) -> (Keys, KeysStatus) {
    let status = (actions.voice_keys(cx)).map(|k| k.now().read(cx).status.clone());
    let keys = Keys::load(&actions.store());
    (keys, status.unwrap_or_default())
}

/// The Keybinds page.
pub struct VoiceKeys {
    actions: Rc<dyn SettingsActions>,
    /// `None` where the app has no global keys.
    keys: Option<Rc<dyn VoiceKeysApi>>,
    now: Entity<KeysNow>,
    release: SliderField,
    /// The key button of each slot, in [`Slot::ALL`] order.
    focus: Vec<FocusHandle>,
    picking: Option<Picking>,
    /// Why the last pick changed nothing, by the row it says so under;
    /// `None` is the desktop's section.
    problems: Vec<(Option<Slot>, SharedString)>,
    shown: bool,
    _subscriptions: Vec<Subscription>,
}

impl VoiceKeys {
    /// The page over the app's `keys`.
    pub fn new(
        actions: Rc<dyn SettingsActions>,
        keys: Option<Rc<dyn VoiceKeysApi>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let now = match &keys {
            Some(keys) => keys.now(),
            None => cx.new(|_| KeysNow::default()),
        };
        let release = SliderField::new(0, 2000, RELEASE_STEP, 0, cx);
        let subs = vec![
            // A closing window takes the page along without leaving it.
            cx.on_release(|this: &mut Self, cx| {
                this.stop_keys(cx);
            }),
            cx.observe(&now, |_, _, cx| cx.notify()),
            release.subscribe(window, cx, |this, ms, _, cx| {
                this.set(registry::PUSH_TO_TALK_RELEASE_MS, ms);
                cx.notify();
            }),
        ];
        Self {
            actions,
            keys,
            now,
            release,
            focus: (Slot::ALL.iter())
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            picking: None,
            problems: Vec::new(),
            shown: false,
            _subscriptions: subs,
        }
    }

    /// The page shows now, or it does not: the keys light up only on it.
    pub fn show(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        self.problems.clear();
        self.stop(cx);
        if let Some(keys) = &self.keys {
            keys.test(shown, cx);
        }
        if shown {
            let ms = self.int(registry::PUSH_TO_TALK_RELEASE_MS);
            self.release.set_value(ms, window, cx);
        }
    }

    fn int(&self, key: &str) -> i64 {
        self.actions.store().int(key)
    }

    fn set(&self, key: &'static str, value: i64) {
        self.actions.store().set(key, SettingValue::Int(value)).ok();
    }

    fn saved(&self) -> Keys {
        Keys::load(&self.actions.store())
    }

    fn portal(&self, cx: &App) -> bool {
        self.now.read(cx).status.backend == Backend::Portal
    }

    fn picking_on(&self, on: bool, cx: &mut App) {
        if let Some(keys) = &self.keys {
            keys.picking(on, cx);
        }
    }

    fn stop_keys(&mut self, cx: &mut App) {
        if self.picking.take().is_some() {
            self.picking_on(false, cx);
        }
        if let Some(keys) = self.keys.as_ref().filter(|_| self.shown) {
            keys.test(false, cx);
        }
    }

    /// Ends the picking, whatever became of it.
    fn stop(&mut self, cx: &mut Context<Self>) {
        if self.picking.take().is_some() {
            self.picking_on(false, cx);
            cx.notify();
        }
    }
}
