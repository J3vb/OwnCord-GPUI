//! What the portal's events mean, apart from the bus: the shortcuts asked
//! for, which keys are down and what is told about them.
//!
//! Copied in part from J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/portal_shortcuts.rs`.

use std::sync::Arc;

use ashpd::desktop::global_shortcuts::{NewShortcut, Shortcut};
use tokio::sync::watch;

use super::super::{
    Held, KeyCode, KeyEvent, KeysStatus, ShortcutNames, Sink, Triggers, Watched, say_held,
};

pub(super) const PORTAL: &str = "org.freedesktop.portal.Desktop";
pub(super) const PUSH_TO_TALK: &str = "push-to-talk";
pub(super) const MUTE: &str = "toggle-mute";
pub(super) const DEAFEN: &str = "toggle-deafen";

/// What the portal's events mean.
pub(super) struct Keys {
    pub(super) watched: Watched,
    pub(super) talking: bool,
    pub(super) status: KeysStatus,
    pub(super) sink: Sink,
    pub(super) shown: watch::Sender<KeysStatus>,
    /// The keys that are down, as the portal says it.
    pub(super) down: Held,
    pub(super) held: watch::Sender<Held>,
}

impl Keys {
    pub(super) fn talk(&mut self, down: bool) {
        if std::mem::replace(&mut self.talking, down) != down {
            (self.sink)(KeyEvent::PushToTalk(down));
        }
        self.down.push_to_talk = down;
        say_held(&self.held, self.down);
    }

    pub(super) fn show(&mut self, status: KeysStatus) {
        self.status = status;
        if !self.status.push_to_talk_works() {
            self.talk(false);
        }
        // No key is bound: the release of one that is down cannot come.
        if self.status.triggers == Triggers::default() && !self.status.unnamed {
            self.down = Held::default();
            say_held(&self.held, self.down);
        }
        self.shown.send_if_modified(|s| {
            let changed = *s != self.status;
            if changed {
                s.clone_from(&self.status);
            }
            changed
        });
    }

    pub(super) fn watch(&mut self, keys: Watched) {
        self.watched = keys;
        if keys.push_to_talk.is_none() {
            self.talk(false);
        }
        self.down = self.down.of(keys);
        say_held(&self.held, self.down);
    }

    pub(super) fn activated(&mut self, id: &str) {
        match id {
            PUSH_TO_TALK if self.watched.push_to_talk.is_some() => self.talk(true),
            MUTE if self.watched.mute.is_some() => {
                (self.sink)(KeyEvent::Mute);
                self.down.mute = true;
            }
            DEAFEN if self.watched.deafen.is_some() => {
                (self.sink)(KeyEvent::Deafen);
                self.down.deafen = true;
            }
            _ => {}
        }
        say_held(&self.held, self.down);
    }

    pub(super) fn deactivated(&mut self, id: &str) {
        match id {
            PUSH_TO_TALK => self.talk(false),
            MUTE => self.down.mute = false,
            DEAFEN => self.down.deafen = false,
            _ => {}
        }
        say_held(&self.held, self.down);
    }

    /// The portal holds these shortcuts: `(id, key as the desktop names
    /// it)`, with an empty name for an unbound one.
    pub(super) fn bound(&mut self, list: &[(String, String)]) {
        let named = |id: &str| {
            list.iter()
                .find(|(i, key)| i == id && !key.is_empty())
                .map(|(_, key)| Arc::from(key.as_str()))
        };
        let triggers = Triggers {
            push_to_talk: named(PUSH_TO_TALK),
            mute: named(MUTE),
            deafen: named(DEAFEN),
        };
        let unnamed = triggers == Triggers::default()
            && [PUSH_TO_TALK, MUTE, DEAFEN]
                .iter()
                .all(|id| list.iter().any(|(i, _)| i == id));
        self.show(KeysStatus {
            triggers,
            unnamed,
            ..self.status.clone()
        });
    }
}

impl Drop for Keys {
    /// However the task ends, no key stays down and no backend is claimed.
    fn drop(&mut self) {
        self.show(KeysStatus::default());
    }
}

pub(super) fn pairs(list: &[Shortcut]) -> Vec<(String, String)> {
    list.iter()
        .map(|s| (s.id().to_owned(), s.trigger_description().to_owned()))
        .collect()
}

/// The key to suggest for push-to-talk.
pub(super) fn suggest_push_to_talk(key: Option<KeyCode>) -> Option<String> {
    key.filter(|k| k.portal_push_to_talk()).map(KeyCode::name)
}

/// The key to suggest for a shortcut: Ctrl+Shift with a letter or digit.
pub(super) fn suggest_shortcut(key: Option<KeyCode>) -> Option<String> {
    // Letters and digits are their capital's ASCII code; F1 is a `p`.
    let c = char::from(key?.0);
    (c.is_ascii_uppercase() || c.is_ascii_digit())
        .then(|| format!("CTRL+SHIFT+{}", c.to_ascii_lowercase()))
}

pub(super) fn shortcuts(names: &ShortcutNames, keys: Watched) -> [NewShortcut; 3] {
    [
        NewShortcut::new(PUSH_TO_TALK, &names.push_to_talk)
            .preferred_trigger(suggest_push_to_talk(keys.push_to_talk).as_deref()),
        NewShortcut::new(MUTE, &names.mute)
            .preferred_trigger(suggest_shortcut(keys.mute).as_deref()),
        NewShortcut::new(DEAFEN, &names.deafen)
            .preferred_trigger(suggest_shortcut(keys.deafen).as_deref()),
    ]
}

impl Held {
    /// `self` where `keys` still watches it.
    pub(super) fn of(self, keys: Watched) -> Self {
        Self {
            push_to_talk: self.push_to_talk && keys.push_to_talk.is_some(),
            mute: self.mute && keys.mute.is_some(),
            deafen: self.deafen && keys.deafen.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::super::super::Backend;
    use super::*;

    fn keys() -> (Keys, Arc<Mutex<Vec<KeyEvent>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = Arc::clone(&seen);
        let key = |vk: u8| Some(KeyCode(vk));
        let keys = Keys {
            watched: Watched {
                push_to_talk: key(0x78),
                mute: key(b'M'),
                deafen: key(b'D'),
            },
            talking: false,
            status: KeysStatus {
                backend: Backend::Portal,
                ..KeysStatus::default()
            },
            sink: Arc::new(move |e| s.lock().unwrap().push(e)),
            shown: watch::channel(KeysStatus::default()).0,
            down: Held::default(),
            held: watch::channel(Held::default()).0,
        };
        (keys, seen)
    }

    fn list(ptt: &str, mute: &str, deafen: &str) -> Vec<(String, String)> {
        [(PUSH_TO_TALK, ptt), (MUTE, mute), (DEAFEN, deafen)]
            .map(|(i, k)| (i.to_owned(), k.to_owned()))
            .to_vec()
    }

    #[test]
    fn events_count_only_while_their_key_is_watched() {
        let (mut k, seen) = keys();
        k.bound(&list("F9", "Ctrl+Shift+M", "Ctrl+Shift+D"));
        k.activated(PUSH_TO_TALK);
        k.activated(PUSH_TO_TALK);
        k.activated(MUTE);
        k.deactivated(PUSH_TO_TALK);
        k.watch(Watched::default());
        k.activated(PUSH_TO_TALK);
        k.activated(DEAFEN);
        k.activated("something-else");
        assert_eq!(
            *seen.lock().unwrap(),
            [
                KeyEvent::PushToTalk(true),
                KeyEvent::Mute,
                KeyEvent::PushToTalk(false)
            ]
        );
    }

    /// Edge case: the desktop's settings unbind the key while it is down,
    /// or the task ends. Nothing would report the release any more.
    #[test]
    fn a_key_that_is_down_goes_up_when_its_shortcut_goes_away() {
        for unbind in [true, false] {
            let (mut k, seen) = keys();
            k.bound(&list("F9", "", ""));
            k.activated(PUSH_TO_TALK);
            if unbind {
                k.bound(&list("", "Ctrl+Shift+M", ""));
            }
            drop(k);
            assert_eq!(
                *seen.lock().unwrap(),
                [KeyEvent::PushToTalk(true), KeyEvent::PushToTalk(false)]
            );
        }
    }

    #[test]
    fn a_portal_that_names_no_key_still_counts_for_push_to_talk() {
        let (mut k, _) = keys();
        k.bound(&list("", "", ""));
        assert!(k.status.unnamed && k.status.push_to_talk_works());
        k.bound(&list("", "", "")[..1]);
        assert!(!k.status.unnamed, "not all three are there");
    }

    #[test]
    fn the_light_follows_the_keys_that_are_down() {
        let (mut k, _) = keys();
        k.bound(&list("F9", "Ctrl+Shift+M", ""));
        let held = k.held.subscribe();
        k.activated(PUSH_TO_TALK);
        k.activated(MUTE);
        let both = Held {
            push_to_talk: true,
            mute: true,
            deafen: false,
        };
        assert_eq!(*held.borrow(), both);
        k.deactivated(MUTE);
        assert!(!held.borrow().mute && held.borrow().push_to_talk);
        k.activated(MUTE);
        // Not watched any more: its release may not come.
        k.watch(Watched::default());
        assert_eq!(*held.borrow(), Held::default());
        k.watch(Watched {
            mute: Some(KeyCode(b'M')),
            ..Watched::default()
        });
        k.activated(MUTE);
        assert!(held.borrow().mute);
        drop(k);
        assert_eq!(*held.borrow(), Held::default());
    }

    #[test]
    fn only_keys_nobody_else_needs_are_suggested() {
        let key = |vk: u8| Some(KeyCode(vk));
        assert_eq!(suggest_push_to_talk(key(0x78)).as_deref(), Some("F9"));
        assert_eq!(suggest_push_to_talk(key(0x20)), None);
        assert_eq!(suggest_shortcut(key(b'M')).as_deref(), Some("CTRL+SHIFT+m"));
        assert_eq!(suggest_shortcut(key(0x70)), None);
    }
}
