//! Keys that work while another app is in front: push-to-talk, and the
//! mute and deafen shortcuts (Ctrl+Shift with a key).
//!
//! - Windows and X11 look at the state of the keyboard every 20 ms
//!   (`poll`), so a key is only observed: every other app still gets it.
//!   The thread sleeps for good while nothing is watched.
//! - Wayland shows an app no keys that are meant for others. There the
//!   desktop's GlobalShortcuts portal delivers them (`portal`), once the
//!   user has bound them in the desktop's own dialog. The desktop keeps a
//!   bound key from the other apps.
//! - Anywhere else nothing can deliver a key ([`Backend::None`]).
//!
//! Copied in part from J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/ptt.rs`, `shortcuts.rs`, `mouse_buttons.rs` and
//! `portal_shortcuts.rs`: key codes are Windows virtual-key codes on every
//! platform, as that client stores them.

mod poll;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

use std::sync::Arc;

use tokio::sync::{oneshot, watch};

/// A key, as its Windows virtual-key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyCode(u8);

/// Mouse 4 and Mouse 5.
pub(crate) const MOUSE_4: u8 = 0x05;
pub(crate) const MOUSE_5: u8 = 0x06;
pub(crate) const SHIFT: u8 = 0x10;
pub(crate) const CTRL: u8 = 0x11;
pub(crate) const ALT: u8 = 0x12;
const CAPS_LOCK: u8 = 0x14;
const SPACE: u8 = 0x20;
const DELETE: u8 = 0x2E;
/// Windows and Super.
pub(crate) const SUPER: u8 = 0x5B;
pub(crate) const F1: u8 = 0x70;
const F12: u8 = 0x7B;
pub(crate) const F24: u8 = 0x87;
/// The key left of 1, by place, whatever the layout puts on it.
pub(crate) const BACKTICK: u8 = 0xC0;

/// The keys between Space and Delete that type nothing.
const NAVIGATION: [u8; 10] = [0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2D, DELETE];

impl KeyCode {
    /// The key of a stored virtual-key code that can be the push-to-talk
    /// key: one that types no text (Space and the key left of 1 are the
    /// exceptions). The poller never looks at any other key for it. Escape
    /// is left out: it closes the settings while a key is being picked.
    pub fn push_to_talk(vk: i32) -> Option<Self> {
        let vk = u8::try_from(vk).ok()?;
        let allowed = matches!(
            vk,
            MOUSE_4 | MOUSE_5 | SHIFT | CTRL | ALT | CAPS_LOCK | SPACE | BACKTICK | F1..=F24
        ) || NAVIGATION.contains(&vk);
        allowed.then_some(Self(vk))
    }

    /// The key of a stored virtual-key code that can go with Ctrl+Shift:
    /// a letter, a digit, F1 to F12, Space or a navigation key.
    pub fn shortcut(vk: i32) -> Option<Self> {
        let vk = u8::try_from(vk).ok()?;
        let allowed =
            matches!(vk, b'0'..=b'9' | b'A'..=b'Z' | F1..=F12 | SPACE) || NAVIGATION.contains(&vk);
        allowed.then_some(Self(vk))
    }

    /// The shortcut key a key press in our own window names: the lower-case
    /// name GPUI gives a key (`m`, `5`, `f7`, `pageup`).
    pub fn from_key_name(name: &str) -> Option<Self> {
        let vk = match name {
            "space" => SPACE,
            "pageup" => 0x21,
            "pagedown" => 0x22,
            "end" => 0x23,
            "home" => 0x24,
            "left" => 0x25,
            "up" => 0x26,
            "right" => 0x27,
            "down" => 0x28,
            "insert" => 0x2D,
            "delete" => 0x2E,
            _ => match (name.as_bytes(), name.strip_prefix('f')) {
                ([c], _) if c.is_ascii_alphanumeric() => c.to_ascii_uppercase(),
                (_, Some(n)) => {
                    let n = n.parse::<u8>().ok().filter(|n| (1..=12).contains(n))?;
                    F1 + n - 1
                }
                _ => return None,
            },
        };
        Self::shortcut(i32::from(vk))
    }

    /// The push-to-talk key a key press in our own window names, for a
    /// portal: F1 to F24.
    pub fn function_key(name: &str) -> Option<Self> {
        let n = name.strip_prefix('f')?.parse::<u8>().ok()?;
        (1..=24).contains(&n).then(|| Self(F1 + n - 1))
    }

    /// The name of the key, as the current client writes it; the arrows as
    /// arrows.
    pub fn name(self) -> String {
        let named = match self.0 {
            MOUSE_4 => "Mouse 4",
            MOUSE_5 => "Mouse 5",
            SHIFT => "Shift",
            CTRL => "Ctrl",
            ALT => "Alt",
            CAPS_LOCK => "Caps Lock",
            SPACE => "Space",
            0x21 => "Page Up",
            0x22 => "Page Down",
            0x23 => "End",
            0x24 => "Home",
            0x25 => "\u{2190}",
            0x26 => "\u{2191}",
            0x27 => "\u{2192}",
            0x28 => "\u{2193}",
            0x2D => "Insert",
            DELETE => "Delete",
            BACKTICK => "`",
            n @ F1..=F24 => return format!("F{}", n.saturating_sub(F1).saturating_add(1)),
            n => return char::from(n).to_string(),
        };
        named.to_owned()
    }

    /// Whether the portal can be asked for it as the push-to-talk key: F1
    /// to F24. The desktop keeps a bound key from the other apps, so one
    /// they need is never asked for.
    pub fn portal_push_to_talk(self) -> bool {
        (F1..=F24).contains(&self.0)
    }

    /// The code as stored.
    pub fn vk(self) -> i32 {
        i32::from(self.0)
    }

    /// Every key that can be the push-to-talk key.
    fn all_push_to_talk() -> Vec<Self> {
        (0..=i32::from(u8::MAX))
            .filter_map(Self::push_to_talk)
            .collect()
    }
}

/// What to watch; the default watches nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Watched {
    /// The push-to-talk key, while push-to-talk is on.
    pub push_to_talk: Option<KeyCode>,
    /// The key that mutes with Ctrl+Shift.
    pub mute: Option<KeyCode>,
    /// The key that deafens with Ctrl+Shift.
    pub deafen: Option<KeyCode>,
}

/// Something a watched key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    /// The push-to-talk key went down (`true`) or up. A key that stops
    /// being watched, or can no longer be seen, while it is down goes up.
    PushToTalk(bool),
    /// The mute shortcut was pressed.
    Mute,
    /// The deafen shortcut was pressed.
    Deafen,
}

/// Which of the watched keys are down now, for a light that shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    /// The push-to-talk key.
    pub push_to_talk: bool,
    /// Ctrl+Shift with the mute key.
    pub mute: bool,
    /// Ctrl+Shift with the deafen key.
    pub deafen: bool,
}

impl Held {
    /// `self` where `keys` still watches it.
    pub(crate) fn of(self, keys: Watched) -> Self {
        Self {
            push_to_talk: self.push_to_talk && keys.push_to_talk.is_some(),
            mute: self.mute && keys.mute.is_some(),
            deafen: self.deafen && keys.deafen.is_some(),
        }
    }
}

/// Says `now` to whoever looks at `held`, if it changed.
pub(crate) fn say_held(held: &watch::Sender<Held>, now: Held) {
    held.send_if_modified(|h| std::mem::replace(h, now) != now);
}

/// How this session delivers global keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Backend {
    /// Looking at the keyboard (Windows, X11).
    Polling,
    /// The desktop's GlobalShortcuts portal (Wayland).
    Portal,
    /// Nothing can deliver a global key.
    #[default]
    None,
}

/// The desktop's own names for the keys bound through the portal; `None`
/// for an unbound one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Triggers {
    /// Push-to-talk.
    pub push_to_talk: Option<Arc<str>>,
    /// Mute.
    pub mute: Option<Arc<str>>,
    /// Deafen.
    pub deafen: Option<Arc<str>>,
}

/// What global keys can do now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeysStatus {
    /// How keys are delivered.
    pub backend: Backend,
    /// Portal: the bound keys.
    pub triggers: Triggers,
    /// Portal: it holds the shortcuts but names none of their keys (the
    /// user assigns them in the desktop's own settings, as on Hyprland).
    pub unnamed: bool,
    /// Portal: it can open its own shortcut settings.
    pub can_configure: bool,
    /// Portal: it refused to serve this app.
    pub refused: bool,
}

impl KeysStatus {
    /// Whether a push-to-talk press can arrive. While it cannot, a
    /// microphone that waits for the key would stay shut for good.
    pub fn push_to_talk_works(&self) -> bool {
        match self.backend {
            Backend::Polling => true,
            Backend::Portal => self.triggers.push_to_talk.is_some() || self.unnamed,
            Backend::None => false,
        }
    }
}

/// Why the portal did not bind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BindError {
    /// This session has no portal for it.
    #[error("the desktop has no global shortcuts portal")]
    Unsupported,
    /// The user closed the dialog.
    #[error("the shortcut dialog was cancelled")]
    Cancelled,
    /// The portal refused or went away.
    #[error("the desktop did not bind the shortcuts")]
    Failed,
}

/// The names the portal's dialog shows for the shortcuts.
#[derive(Debug, Clone)]
pub struct ShortcutNames {
    /// Push-to-talk.
    pub push_to_talk: String,
    /// Mute.
    pub mute: String,
    /// Deafen.
    pub deafen: String,
}

enum Source {
    Poll(poll::Poller),
    #[cfg(target_os = "linux")]
    Portal(portal::Portal),
    None,
}

/// The global keys of this process. Dropping it stops watching.
pub struct GlobalKeys {
    source: Source,
    status: watch::Receiver<KeysStatus>,
    held: watch::Receiver<Held>,
}

impl std::fmt::Debug for GlobalKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlobalKeys")
            .field("status", &*self.status.borrow())
            .finish_non_exhaustive()
    }
}

/// Where key events go; called from a background thread or task, and must
/// not block.
pub(crate) type Sink = Arc<dyn Fn(KeyEvent) + Send + Sync>;

impl GlobalKeys {
    /// Picks the backend of this session; nothing is watched yet. Call it
    /// inside the tokio runtime (the portal's connection runs on it).
    pub fn start(
        app_id: &str,
        names: ShortcutNames,
        sink: impl Fn(KeyEvent) + Send + Sync + 'static,
    ) -> Self {
        let sink: Sink = Arc::new(sink);
        let (held_tx, held) = watch::channel(Held::default());
        #[cfg(target_os = "linux")]
        if wayland_session(|k| std::env::var(k).ok()) {
            let (portal, status) = portal::Portal::start(app_id, names, sink, held_tx);
            return Self {
                source: Source::Portal(portal),
                status,
                held,
            };
        }
        let _ = (app_id, names);
        let (status_tx, status) = watch::channel(KeysStatus::default());
        #[cfg(windows)]
        let open = windows::Keyboard::open;
        #[cfg(target_os = "linux")]
        let open = x11::Keyboard::open;
        #[cfg(any(windows, target_os = "linux"))]
        let source =
            poll::Poller::start(open, sink, status_tx, held_tx).map_or(Source::None, Source::Poll);
        #[cfg(not(any(windows, target_os = "linux")))]
        let source = {
            let _ = (sink, status_tx, held_tx);
            Source::None
        };
        Self {
            source,
            status,
            held,
        }
    }

    /// Watches `keys` from now on, in place of what was watched.
    pub fn watch(&self, keys: Watched) {
        match &self.source {
            Source::Poll(p) => p.watch(keys),
            #[cfg(target_os = "linux")]
            Source::Portal(p) => p.watch(keys),
            Source::None => {}
        }
    }

    /// Waits for the user to press a key that can be the push-to-talk key;
    /// a key held already counts once it is pressed again. `None` when
    /// keys cannot be read here. Dropping the receiver ends it; a second
    /// capture replaces the first.
    pub fn capture(&self) -> Option<oneshot::Receiver<KeyCode>> {
        match &self.source {
            Source::Poll(p) => Some(p.capture()),
            #[cfg(target_os = "linux")]
            Source::Portal(_) => None,
            Source::None => None,
        }
    }

    /// What global keys can do, now and on every change.
    pub fn status(&self) -> watch::Receiver<KeysStatus> {
        self.status.clone()
    }

    /// Which watched keys are down, now and on every change.
    pub fn held(&self) -> watch::Receiver<Held> {
        self.held.clone()
    }

    /// Portal: asks the desktop to bind the three shortcuts, with `keys` as
    /// the suggested ones; waits for the user in the desktop's dialog.
    ///
    /// # Errors
    ///
    /// See [`BindError`].
    pub async fn bind(&self, keys: Watched) -> Result<(), BindError> {
        match &self.source {
            #[cfg(target_os = "linux")]
            Source::Portal(p) => p.bind(keys).await,
            _ => {
                let _ = keys;
                Err(BindError::Unsupported)
            }
        }
    }

    /// Portal: opens the desktop's own shortcut settings.
    ///
    /// # Errors
    ///
    /// See [`BindError`].
    pub async fn configure(&self) -> Result<(), BindError> {
        match &self.source {
            #[cfg(target_os = "linux")]
            Source::Portal(p) => p.configure().await,
            _ => Err(BindError::Unsupported),
        }
    }
}

/// Whether this is a Wayland session. XWayland does not change that: it
/// shows keys only while an X11 window has the focus.
#[cfg(target_os = "linux")]
fn wayland_session(var: impl Fn(&str) -> Option<String>) -> bool {
    var("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty())
        || var("XDG_SESSION_TYPE").is_some_and(|t| t.eq_ignore_ascii_case("wayland"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_to_talk_takes_no_key_that_types_text() {
        for vk in [
            i32::from(b'A'),
            i32::from(b'5'),
            0x0D,
            0x1B,
            0x5B,
            0xBA,
            0,
            -1,
            300,
        ] {
            assert_eq!(KeyCode::push_to_talk(vk), None, "{vk:#x}");
        }
        for vk in [
            0x05, 0x06, 0x10, 0x11, 0x12, 0x14, 0x20, 0x21, 0x2E, 0x70, 0x87, 0xC0,
        ] {
            assert_eq!(KeyCode::push_to_talk(vk).map(KeyCode::vk), Some(vk));
        }
        assert_eq!(KeyCode::all_push_to_talk().len(), 42);
    }

    #[test]
    fn a_shortcut_key_is_a_letter_digit_function_or_navigation_key() {
        for vk in [i32::from(b'M'), i32::from(b'0'), 0x7B, 0x20, 0x25] {
            assert!(KeyCode::shortcut(vk).is_some(), "{vk:#x}");
        }
        for vk in [0x7C, 0x10, 0x14, 0xC0, 0x05] {
            assert!(KeyCode::shortcut(vk).is_none(), "{vk:#x}");
        }
    }

    #[test]
    fn a_key_press_in_our_window_names_the_same_key() {
        for (name, vk) in [
            ("m", 0x4D),
            ("f", 0x46),
            ("5", 0x35),
            ("f1", 0x70),
            ("f12", 0x7B),
            ("space", 0x20),
            ("up", 0x26),
        ] {
            assert_eq!(KeyCode::from_key_name(name).map(KeyCode::vk), Some(vk));
        }
        assert_eq!(KeyCode::function_key("f13").map(KeyCode::vk), Some(0x7C));
        for name in ["f", "f0", "f25", "m"] {
            assert_eq!(KeyCode::function_key(name), None, "{name}");
        }
        for name in ["f0", "f13", "é", "+", "shift", "enter", ""] {
            assert_eq!(KeyCode::from_key_name(name), None, "{name}");
        }
    }

    #[test]
    fn the_portal_counts_only_with_its_key_bound() {
        let mut s = KeysStatus {
            backend: Backend::Portal,
            ..KeysStatus::default()
        };
        assert!(!s.push_to_talk_works());
        s.triggers.mute = Some("Ctrl+Shift+M".into());
        assert!(!s.push_to_talk_works());
        s.triggers.push_to_talk = Some("F9".into());
        assert!(s.push_to_talk_works());
    }

    #[test]
    fn keys_have_the_names_people_know() {
        let name = |vk| KeyCode(vk).name();
        assert_eq!(name(0x05), "Mouse 4");
        assert_eq!(name(b'M'), "M");
        assert_eq!(name(0x70), "F1");
        assert_eq!(name(0x87), "F24");
        assert_eq!(name(0x26), "\u{2191}");
        for key in KeyCode::all_push_to_talk() {
            assert!(!key.name().chars().any(char::is_control), "{key:?}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn xwayland_is_still_a_wayland_session() {
        let env = |pairs: &'static [(&str, &str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        assert!(wayland_session(env(&[
            ("DISPLAY", ":0"),
            ("WAYLAND_DISPLAY", "wayland-0")
        ])));
        assert!(wayland_session(env(&[("XDG_SESSION_TYPE", "Wayland")])));
        assert!(!wayland_session(env(&[
            ("DISPLAY", ":0"),
            ("WAYLAND_DISPLAY", "")
        ])));
    }
}
