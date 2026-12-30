//! The keys a user can pick (D-630): which there are, how one is stored and
//! which are refused. The rules follow the current client
//! (J3vb/OwnCord `Client/src/lib/prefs/keybinds.ts` and
//! `Client/src/lib/voice/voiceShortcuts.ts`).

use crate::platform::global_keys::KeyCode;
use crate::settings::{SettingsStore, registry};

/// Marks a stored code that names its modifiers. A smaller code is the key
/// alone and means Ctrl+Shift with it.
pub(crate) const NAMED: i64 = 0x1000;
pub(crate) const CTRL: i64 = 0x100;
pub(crate) const SHIFT: i64 = 0x200;
const ALT: i64 = 0x400;
/// The largest stored code.
pub(crate) const MAX_CODE: i64 = NAMED + CTRL + SHIFT + ALT + 0xFF;

/// A key with the modifiers held with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyCombo {
    /// The key.
    pub key: KeyCode,
    /// Ctrl is held.
    pub ctrl: bool,
    /// Shift is held.
    pub shift: bool,
    /// Alt is held.
    pub alt: bool,
}

impl KeyCombo {
    /// Ctrl+Shift with `key`.
    #[must_use]
    pub const fn ctrl_shift(key: KeyCode) -> Self {
        Self {
            key,
            ctrl: true,
            shift: true,
            alt: false,
        }
    }

    /// The stored code.
    #[must_use]
    pub fn code(self) -> i64 {
        let bit = |on: bool, bit: i64| if on { bit } else { 0 };
        NAMED
            + bit(self.ctrl, CTRL)
            + bit(self.shift, SHIFT)
            + bit(self.alt, ALT)
            + i64::from(self.key.vk())
    }

    /// The combination of a stored code; `None` for no key.
    #[must_use]
    pub fn from_code(code: i64) -> Option<Self> {
        let key = KeyCode::shortcut(i32::try_from(code & 0xFF).ok()?)?;
        match code {
            0..=0xFF => Some(Self::ctrl_shift(key)),
            NAMED..=MAX_CODE => Some(Self {
                key,
                ctrl: code & CTRL != 0,
                shift: code & SHIFT != 0,
                alt: code & ALT != 0,
            }),
            _ => None,
        }
    }

    /// The keystroke as the key bindings write it: `ctrl-shift-pageup`.
    #[must_use]
    pub fn keystroke(self) -> String {
        let key = match self.key.vk() {
            0x20 => "space".to_owned(),
            0x21 => "pageup".to_owned(),
            0x22 => "pagedown".to_owned(),
            0x23 => "end".to_owned(),
            0x24 => "home".to_owned(),
            0x25 => "left".to_owned(),
            0x26 => "up".to_owned(),
            0x27 => "right".to_owned(),
            0x28 => "down".to_owned(),
            0x2D => "insert".to_owned(),
            0x2E => "delete".to_owned(),
            _ => self.key.name().to_lowercase(),
        };
        let held = [
            (self.ctrl, "ctrl-"),
            (self.alt, "alt-"),
            (self.shift, "shift-"),
        ];
        let held = held.iter().filter(|(on, _)| *on).map(|(_, name)| *name);
        held.chain([key.as_str()]).collect()
    }

    /// As the current client writes it: `Ctrl + Shift + V`.
    #[must_use]
    pub fn label(self) -> String {
        let held = [
            (self.ctrl, "Ctrl"),
            (self.shift, "Shift"),
            (self.alt, "Alt"),
        ];
        let held = held.iter().filter(|(on, _)| *on).map(|(_, name)| *name);
        let key = self.key.name();
        held.chain([key.as_str()]).collect::<Vec<_>>().join(" + ")
    }

    fn is_function_key(self) -> bool {
        (0x70..=0x7B).contains(&self.key.vk())
    }

    /// Arrows, Home, End, Insert and Delete.
    fn moves_the_caret(self) -> bool {
        matches!(self.key.vk(), 0x23..=0x28 | 0x2D | 0x2E)
    }

    /// Kept by the system.
    fn kept_by_system(self) -> bool {
        let vk = self.key.vk();
        if self.alt {
            // Alt+F4, Alt+Space, and Ctrl+Alt, which is AltGr on Windows.
            return self.ctrl || vk == 0x73 || vk == 0x20;
        }
        if matches!(vk, 0x74 | 0x7A | 0x7B) {
            return true;
        }
        let is = |letters: &[u8]| letters.iter().any(|l| i32::from(*l) == vk);
        match (self.ctrl, self.shift) {
            (true, true) => is(b"RIJ"),
            (true, false) => is(b"RP"),
            (false, shift) => shift && vk == 0x79,
        }
    }

    /// Text editing a focused field keeps.
    fn kept_for_text(self) -> bool {
        if !self.ctrl {
            return false;
        }
        let letters: &[u8] = if self.shift { b"Z" } else { b"ACVXZY" };
        letters.iter().any(|l| i32::from(*l) == self.key.vk())
            || (!self.alt && self.moves_the_caret())
    }

    /// The app's own shortcuts that stay as they are.
    fn fixed(self) -> bool {
        let is = |letters: &[u8]| letters.iter().any(|l| i32::from(*l) == self.key.vk());
        let steps = self.alt && !self.ctrl && matches!(self.key.vk(), 0x26 | 0x28);
        let ctrl = self.ctrl && !self.alt;
        steps || (ctrl && is(b"K0")) || (ctrl && !self.shift && is(b"BIUMD"))
    }
}

/// An action with a key of its own, in the current client's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    /// Turns the camera on or off.
    Camera,
    /// Shares a screen, or stops.
    ScreenShare,
    /// Leaves the call.
    Disconnect,
    /// Streamer mode on or off.
    Streamer,
    /// Searches the messages.
    Search,
    /// Chooses files to upload.
    Upload,
    /// The emoji picker.
    Emoji,
    /// The GIF picker.
    Gif,
}

impl KeyAction {
    /// Every action.
    pub const ALL: [Self; 8] = [
        Self::Camera,
        Self::ScreenShare,
        Self::Disconnect,
        Self::Streamer,
        Self::Search,
        Self::Upload,
        Self::Emoji,
        Self::Gif,
    ];

    /// The setting that keeps its key.
    #[must_use]
    pub const fn setting(self) -> &'static str {
        match self {
            Self::Camera => registry::CAMERA_KEY,
            Self::ScreenShare => registry::SCREEN_SHARE_KEY,
            Self::Disconnect => registry::DISCONNECT_KEY,
            Self::Streamer => registry::STREAMER_KEY,
            Self::Search => registry::SEARCH_KEY,
            Self::Upload => registry::UPLOAD_KEY,
            Self::Emoji => registry::EMOJI_KEY,
            Self::Gif => registry::GIF_KEY,
        }
    }

    /// Its name in the current client.
    pub(crate) const fn current_id(self) -> &'static str {
        match self {
            Self::Camera => "toggleCamera",
            Self::ScreenShare => "toggleScreenshare",
            Self::Disconnect => "disconnect",
            Self::Streamer => "toggleStreamerMode",
            Self::Search => "search",
            Self::Upload => "uploadFile",
            Self::Emoji => "emojiPicker",
            Self::Gif => "gifPicker",
        }
    }

    /// The key it has at first.
    #[must_use]
    pub fn first(self) -> Option<KeyCombo> {
        let code = registry::find(self.setting()).and_then(|d| d.default.as_int());
        KeyCombo::from_code(code.unwrap_or(0))
    }

    const fn at(self) -> usize {
        self as usize
    }
}

/// Who has a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// The mute shortcut.
    Mute,
    /// The deafen shortcut.
    Deafen,
    /// An action's key.
    Action(KeyAction),
}

/// Why a key is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A letter or the like needs Ctrl or Alt.
    NeedsModifier,
    /// The system or text editing keeps it.
    Reserved,
    /// It is a fixed shortcut of the app.
    Fixed,
    /// It is the push-to-talk key.
    PushToTalk,
    /// Another shortcut has it.
    UsedBy(Holder),
}

/// The keys that are in use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keys {
    /// Push-to-talk's key, whatever the input mode.
    pub talk: Option<KeyCode>,
    /// The key that mutes with Ctrl+Shift.
    pub mute: Option<KeyCode>,
    /// The key that deafens with Ctrl+Shift.
    pub deafen: Option<KeyCode>,
    actions: [Option<KeyCombo>; 8],
}

impl Keys {
    /// The keys as saved. A saved key that is refused (an edited file) gives
    /// way to the first one, or to none where that is taken too; of two with
    /// one key the earlier in [`KeyAction::ALL`] keeps it.
    #[must_use]
    pub fn load(store: &SettingsStore) -> Self {
        let code = |name| store.int(name);
        let key = |name| {
            let code = i32::try_from(code(name)).ok()?;
            KeyCode::shortcut(code)
        };
        let talk = i32::try_from(code(registry::PUSH_TO_TALK_KEY))
            .ok()
            .and_then(KeyCode::push_to_talk);
        let mute = key(registry::MUTE_KEY);
        let deafen = key(registry::DEAFEN_KEY).filter(|k| Some(*k) != mute);
        let mut keys = Self {
            talk,
            mute,
            deafen,
            actions: [None; 8],
        };
        let saved = KeyAction::ALL.map(|a| (a, KeyCombo::from_code(code(a.setting())), a.first()));
        // What the user picked goes before what another action has at first.
        for (action, saved, first) in saved {
            if let Some(combo) = saved.filter(|c| Some(*c) != first) {
                keys.take(action, combo);
            }
        }
        for (action, saved, first) in saved {
            let waits = keys.of(action).is_none() && saved.is_some();
            if let Some(combo) = first.filter(|_| waits) {
                keys.take(action, combo);
            }
        }
        keys
    }

    fn take(&mut self, action: KeyAction, combo: KeyCombo) {
        let free = self.refusal(action, combo).is_none();
        if let Some(slot) = self.actions.get_mut(action.at()).filter(|_| free) {
            *slot = Some(combo);
        }
    }

    /// The key of `action`.
    #[must_use]
    pub fn of(&self, action: KeyAction) -> Option<KeyCombo> {
        self.actions.get(action.at()).copied().flatten()
    }

    fn action_on(&self, combo: KeyCombo, but: Option<KeyAction>) -> Option<KeyAction> {
        KeyAction::ALL
            .into_iter()
            .find(|a| Some(*a) != but && self.of(*a) == Some(combo))
    }

    /// Why `action` cannot have `combo`.
    #[must_use]
    pub fn refusal(&self, action: KeyAction, combo: KeyCombo) -> Option<Refusal> {
        if !combo.ctrl && !combo.alt && !combo.is_function_key() {
            return Some(Refusal::NeedsModifier);
        }
        if combo.kept_by_system() || combo.kept_for_text() {
            return Some(Refusal::Reserved);
        }
        if combo.fixed() {
            return Some(Refusal::Fixed);
        }
        // Push-to-talk ignores the modifiers, so it has its key in any of them.
        if self.talk == Some(combo.key) {
            return Some(Refusal::PushToTalk);
        }
        let voice = combo == KeyCombo::ctrl_shift(combo.key);
        if voice && self.mute == Some(combo.key) {
            return Some(Refusal::UsedBy(Holder::Mute));
        }
        if voice && self.deafen == Some(combo.key) {
            return Some(Refusal::UsedBy(Holder::Deafen));
        }
        self.action_on(combo, Some(action))
            .map(|a| Refusal::UsedBy(Holder::Action(a)))
    }

    /// Why `holder` (mute or deafen) cannot have Ctrl+Shift with `key`.
    #[must_use]
    pub fn global_refusal(&self, holder: Holder, key: KeyCode) -> Option<Refusal> {
        let combo = KeyCombo::ctrl_shift(key);
        if combo.kept_by_system() || combo.kept_for_text() || combo.fixed() {
            return Some(Refusal::Fixed);
        }
        if self.talk == Some(key) {
            return Some(Refusal::PushToTalk);
        }
        if holder != Holder::Mute && self.mute == Some(key) {
            return Some(Refusal::UsedBy(Holder::Mute));
        }
        if holder != Holder::Deafen && self.deafen == Some(key) {
            return Some(Refusal::UsedBy(Holder::Deafen));
        }
        self.action_on(combo, None)
            .map(|a| Refusal::UsedBy(Holder::Action(a)))
    }

    /// Who has `key`, which push-to-talk would take with any modifiers.
    #[must_use]
    pub fn talk_holder(&self, key: KeyCode) -> Option<Holder> {
        if self.mute == Some(key) {
            return Some(Holder::Mute);
        }
        if self.deafen == Some(key) {
            return Some(Holder::Deafen);
        }
        KeyAction::ALL
            .into_iter()
            .find(|a| self.of(*a).is_some_and(|c| c.key == key))
            .map(Holder::Action)
    }
}

#[cfg(test)]
mod tests;
