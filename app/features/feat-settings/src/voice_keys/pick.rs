//! Picking a key, and putting one back.

use std::time::Duration;

use gpui::{Context, KeystrokeEvent, SharedString};
use owncord_client::keybinds::{Holder, KeyAction, KeyCombo, Refusal};
use owncord_client::platform::global_keys::{BindError, KeyCode, Watched};
use owncord_ui::{Key, Text};

use super::{Picking, Slot, VoiceKeys};

/// How long a key button waits for a key.
const WAIT: Duration = Duration::from_secs(10);

fn text(key: Key) -> SharedString {
    Text::new(key).resolve()
}

/// What the shortcut of `holder` is called.
fn action_name(holder: Holder) -> String {
    let slot = match holder {
        Holder::Mute => Slot::Mute,
        Holder::Deafen => Slot::Deafen,
        Holder::Action(action) => Slot::Action(action),
    };
    text(slot.label()).to_string()
}

fn why(refusal: Refusal) -> SharedString {
    match refusal {
        Refusal::NeedsModifier => text(Key::KeybindsNeedsModifier),
        Refusal::Reserved => text(Key::KeybindsReserved),
        Refusal::Fixed => text(Key::KeybindsFixed),
        Refusal::PushToTalk => text(Key::KeybindsUsedByTalk),
        Refusal::UsedBy(holder) => Text::new(Key::KeybindsUsedBy)
            .arg("action", action_name(holder))
            .resolve(),
    }
}

impl VoiceKeys {
    /// The user picks a key for `slot`: the next one pressed.
    pub(super) fn pick(&mut self, slot: Slot, cx: &mut Context<Self>) {
        self.stop(cx);
        self.problems.clear();
        let captured = if slot == Slot::Talk && !self.portal(cx) {
            // The keyboard is looked at: that sees modifiers and the mouse.
            let Some(key) = self.keys.as_ref().and_then(|k| k.capture(cx)) else {
                return;
            };
            Some(key)
        } else {
            None
        };
        self.picking_on(true, cx);
        let me = cx.weak_entity();
        // Ahead of the key bindings: the pressed key is picked, nothing else.
        let keys = cx.intercept_keystrokes(move |ev: &KeystrokeEvent, _, cx| {
            me.update(cx, |this, cx| this.pressed(ev, cx)).ok();
        });
        let timer = cx.background_executor().timer(WAIT);
        let mut waits = vec![cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| this.stop(cx)).ok();
        })];
        waits.extend(captured.map(|key| {
            cx.spawn(async move |this, cx| {
                let key = key.await;
                this.update(cx, |this, cx| match key {
                    Some(key) => this.picked_talk(key, cx),
                    None => this.stop(cx),
                })
                .ok();
            })
        }));
        self.picking = Some(Picking {
            slot,
            asked: false,
            _keys: Some(keys),
            _waits: waits,
        });
        cx.notify();
    }

    fn pressed(&mut self, ev: &KeystrokeEvent, cx: &mut Context<Self>) {
        let Some(slot) = self.picking.as_ref().map(|p| p.slot) else {
            return;
        };
        let name = ev.keystroke.key.as_str();
        if name == "tab" && slot != Slot::Talk {
            // The focus moves on; the picking must not follow it.
            self.stop(cx);
            return;
        }
        cx.stop_propagation();
        if name == "escape" {
            self.stop(cx);
            return;
        }
        let key = match slot {
            Slot::Talk if self.portal(cx) => KeyCode::function_key(name),
            Slot::Talk => None,
            _ => KeyCode::from_key_name(name),
        };
        // A modifier alone, or a key that cannot be one: go on waiting.
        let Some(key) = key else {
            return;
        };
        match slot {
            Slot::Talk => self.picked_talk(key, cx),
            Slot::Mute => self.picked_global(slot, Holder::Mute, key, cx),
            Slot::Deafen => self.picked_global(slot, Holder::Deafen, key, cx),
            Slot::Action(action) => {
                let m = ev.keystroke.modifiers;
                // Windows or Super, and Ctrl+Alt (AltGr), are never taken.
                if m.platform || (m.control && m.alt) {
                    self.refuse(slot, why(Refusal::Reserved), cx);
                    return;
                }
                let combo = KeyCombo {
                    key,
                    ctrl: m.control,
                    shift: m.shift,
                    alt: m.alt,
                };
                self.take(action, combo, cx);
            }
        }
    }

    fn refuse(&mut self, slot: Slot, why: SharedString, cx: &mut Context<Self>) {
        self.problems = vec![(Some(slot), why)];
        self.stop(cx);
        cx.notify();
    }

    fn done(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        cx.notify();
    }

    fn take(&mut self, action: KeyAction, combo: KeyCombo, cx: &mut Context<Self>) {
        match self.saved().refusal(action, combo) {
            Some(refusal) => self.refuse(Slot::Action(action), why(refusal), cx),
            None => {
                self.set(action.setting(), combo.code());
                self.done(cx);
            }
        }
    }

    fn picked_global(&mut self, slot: Slot, holder: Holder, key: KeyCode, cx: &mut Context<Self>) {
        if self.saved().global_refusal(holder, key).is_some() {
            self.refuse(slot, text(Key::KeybindsGlobalConflict), cx);
            return;
        }
        self.set(slot.setting(), i64::from(key.vk()));
        self.done(cx);
    }

    fn picked_talk(&mut self, key: KeyCode, cx: &mut Context<Self>) {
        if let Some(holder) = self.saved().talk_holder(key) {
            let why = Text::new(Key::KeybindsTalkKeyInUse).arg("action", action_name(holder));
            self.refuse(Slot::Talk, why.resolve(), cx);
            return;
        }
        if self.portal(cx) {
            self.bind(Some(key), Some(Slot::Talk), cx);
            return;
        }
        self.set(Slot::Talk.setting(), i64::from(key.vk()));
        self.done(cx);
    }

    /// Asks the desktop for the three keys, push-to-talk with `talk` (or
    /// the one it has). What goes wrong is said under `from`.
    pub(super) fn bind(
        &mut self,
        talk: Option<KeyCode>,
        from: Option<Slot>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.keys.clone() else {
            return;
        };
        let saved = self.saved();
        let keys = Watched {
            push_to_talk: talk.or(saved.talk),
            mute: saved.mute,
            deafen: saved.deafen,
        };
        self.problems.clear();
        api.picking(true, cx);
        let answer = api.bind(keys, cx);
        let wait = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Err(e) = answer {
                    let why = match e {
                        BindError::Cancelled => Key::KeybindsPortalCancelled,
                        BindError::Failed | BindError::Unsupported => Key::KeybindsPortalFailed,
                    };
                    this.problems = vec![(from, text(why))];
                }
                this.done(cx);
            })
            .ok();
        });
        self.picking = Some(Picking {
            slot: Slot::Talk,
            asked: true,
            _keys: None,
            _waits: vec![wait],
        });
        cx.notify();
    }

    pub(super) fn configure(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.keys.clone() else {
            return;
        };
        self.problems.clear();
        let answer = api.configure(cx);
        cx.spawn(async move |this, cx| {
            if answer.await.is_err() {
                this.update(cx, |this, cx| {
                    this.problems = vec![(None, text(Key::KeybindsPortalFailed))];
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        cx.notify();
    }

    /// Push-to-talk has no key.
    pub(super) fn clear_talk(&mut self, cx: &mut Context<Self>) {
        self.problems.clear();
        self.set(Slot::Talk.setting(), 0);
        self.done(cx);
    }

    /// Back to the key `action` had at first, unless another has it now.
    pub(super) fn reset(&mut self, action: KeyAction, cx: &mut Context<Self>) {
        self.stop(cx);
        self.problems.clear();
        match action.first() {
            Some(first) => self.take(action, first, cx),
            None => self.remove(action, cx),
        }
    }

    pub(super) fn remove(&mut self, action: KeyAction, cx: &mut Context<Self>) {
        self.problems.clear();
        self.set(action.setting(), 0);
        self.done(cx);
    }

    /// Every action back to its first key. One whose first key mute, deafen
    /// or push-to-talk has now is left without, and its row says why.
    pub(super) fn reset_all(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        for action in KeyAction::ALL {
            let code = action.first().map_or(0, KeyCombo::code);
            self.set(action.setting(), code);
        }
        let keys = self.saved();
        let lost = KeyAction::ALL.into_iter().filter_map(|action| {
            let first = action.first().filter(|_| keys.of(action).is_none())?;
            Some((action, keys.refusal(action, first)?))
        });
        let lost: Vec<_> = lost.collect();
        for (action, _) in &lost {
            self.set(action.setting(), 0);
        }
        self.problems = (lost.into_iter())
            .map(|(action, refusal)| (Some(Slot::Action(action)), why(refusal)))
            .collect();
        cx.notify();
    }
}
