//! The voice keys on the Keybinds page (UI-61): push-to-talk, mute and
//! deafen as tiles with a light that shows a key that is down, how long
//! push-to-talk keeps sending after its release, and the key that leaves
//! the call. Which keys are refused follows the current client
//! (J3vb/OwnCord `Client/src/lib/voice/voiceShortcuts.ts`,
//! `Client/src/lib/prefs/keybinds.ts` and
//! `Client/src/features/settings/pttControls.ts`).

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement as _, KeystrokeEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::SettingValue;
use owncord_client::platform::global_keys::{
    Backend, BindError, Held, KeyCode, KeysStatus, Watched,
};
use owncord_client::settings::registry;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::theme::MONO_FONT;
use owncord_ui::{Button, ButtonKind, Key, SliderField, Text, Theme};

use crate::SettingsActions;
use crate::pages::{Setting, row, section};
use crate::search::marked;

/// How long a tile waits for a key.
const WAIT: Duration = Duration::from_secs(10);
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

/// One of the voice keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Talk,
    Mute,
    Deafen,
    Disconnect,
    Streamer,
}

impl Slot {
    const ALL: [Self; 5] = [
        Self::Talk,
        Self::Mute,
        Self::Deafen,
        Self::Disconnect,
        Self::Streamer,
    ];

    fn setting(self) -> &'static str {
        match self {
            Self::Talk => registry::PUSH_TO_TALK_KEY,
            Self::Mute => registry::MUTE_KEY,
            Self::Deafen => registry::DEAFEN_KEY,
            Self::Disconnect => registry::DISCONNECT_KEY,
            Self::Streamer => registry::STREAMER_KEY,
        }
    }

    fn label(self) -> Key {
        match self {
            Self::Talk => Key::VoiceKeyTalk,
            Self::Mute => Key::Mute,
            Self::Deafen => Key::Deafen,
            Self::Disconnect => Key::VoiceKeyDisconnect,
            Self::Streamer => Key::StreamerKey,
        }
    }

    /// The end of its element ids.
    fn name(self) -> &'static str {
        match self {
            Self::Talk => "talk",
            Self::Mute => "mute",
            Self::Deafen => "deafen",
            Self::Disconnect => "disconnect",
            Self::Streamer => "streamer",
        }
    }

    /// Works only while the app is in front, and has no key at first.
    const fn here_only(self) -> bool {
        matches!(self, Self::Disconnect | Self::Streamer)
    }

    /// The code it has at first; 0 is no key.
    fn default_code(self) -> i64 {
        registry::find(self.setting())
            .and_then(|d| d.default.as_int())
            .unwrap_or(0)
    }

    /// The key of a stored code, if it can be this one.
    fn key(self, code: i64) -> Option<KeyCode> {
        let code = i32::try_from(code).ok()?;
        match self {
            Self::Talk => KeyCode::push_to_talk(code),
            _ => KeyCode::shortcut(code),
        }
    }
}

/// Whether something else acts on Ctrl+Shift with the key named `name`:
/// a key binding of this app, or a text field's own.
fn taken(name: &str, cx: &App) -> bool {
    const TEXT: [&str; 9] = [
        "z", "left", "right", "up", "down", "home", "end", "insert", "delete",
    ];
    if TEXT.contains(&name) {
        return true;
    }
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    keymap.bindings().any(|b| match b.keystrokes() {
        [stroke] => {
            let m = stroke.modifiers();
            m.control && m.shift && !m.alt && !m.platform && stroke.key() == name
        }
        _ => false,
    })
}

/// What the key of `slot` is called: by the desktop where it holds it, else
/// by `key`, with `between` between the keys of the combination. `None`
/// without one.
fn named(
    slot: Slot,
    key: Option<KeyCode>,
    status: &KeysStatus,
    between: &str,
) -> Option<SharedString> {
    if status.backend == Backend::Portal {
        let theirs = match slot {
            Slot::Talk => &status.triggers.push_to_talk,
            Slot::Mute => &status.triggers.mute,
            Slot::Deafen => &status.triggers.deafen,
            Slot::Disconnect | Slot::Streamer => &None,
        };
        if let Some(name) = theirs {
            return Some(SharedString::from(name.to_string()));
        }
        if status.unnamed && !slot.here_only() {
            return Some(Text::new(Key::VoiceKeySetInDesktop).resolve());
        }
        if slot == Slot::Talk {
            return None;
        }
    }
    let key = key?;
    Some(match slot {
        Slot::Talk => key.name().into(),
        _ => ["Ctrl", "Shift", &key.name()].join(between).into(),
    })
}

/// The voice keys that have a key now, for the list of shortcuts: what each
/// does and what it is called.
pub(crate) fn listed(actions: &dyn SettingsActions, cx: &mut App) -> Vec<(Key, SharedString)> {
    let status = (actions.voice_keys(cx)).map(|k| k.now().read(cx).status.clone());
    let Some(status) = status else {
        return Vec::new();
    };
    let store = actions.store();
    Slot::ALL
        .into_iter()
        .filter(|slot| *slot != Slot::Talk || status.backend != Backend::None)
        .filter_map(|slot| {
            let key = slot.key(store.int(slot.setting()));
            Some((slot.label(), named(slot, key, &status, " + ")?))
        })
        .collect()
}

/// A key being picked. Dropping it ends that.
struct Picking {
    slot: Slot,
    /// The desktop's dialog has it now.
    asked: bool,
    _keys: Option<Subscription>,
    _waits: Vec<Task<()>>,
}

/// The settings of this part, with their labels: the search matches them.
pub const SETTINGS: &[Setting] = &[
    Setting::new(registry::PUSH_TO_TALK_KEY, Key::VoiceKeyTalk),
    Setting::new(registry::MUTE_KEY, Key::Mute),
    Setting::new(registry::DEAFEN_KEY, Key::Deafen),
    Setting::new(registry::PUSH_TO_TALK_RELEASE_MS, Key::VoiceKeyRelease),
    Setting::new(registry::DISCONNECT_KEY, Key::VoiceKeyDisconnect),
    Setting::new(registry::STREAMER_KEY, Key::StreamerKey),
];

/// Its headings and notes, matched too.
pub const TEXTS: &[Key] = &[
    Key::VoiceKeysHeading,
    Key::VoiceKeyReleaseDesc,
    Key::VoiceKeyDisconnectDesc,
];

/// The voice keys part of the Keybinds page.
pub struct VoiceKeys {
    actions: Rc<dyn SettingsActions>,
    keys: Rc<dyn VoiceKeysApi>,
    now: Entity<KeysNow>,
    release: SliderField,
    /// The links of each slot, in [`Slot::ALL`] order.
    focus: [[FocusHandle; 2]; 5],
    picking: Option<Picking>,
    /// Why the last pick changed nothing.
    problem: Option<SharedString>,
    shown: bool,
    _subscriptions: Vec<Subscription>,
}

impl VoiceKeys {
    /// The part over the app's `keys`.
    pub fn new(
        actions: Rc<dyn SettingsActions>,
        keys: Rc<dyn VoiceKeysApi>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let now = keys.now();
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
            focus: std::array::from_fn(|_| {
                std::array::from_fn(|_| cx.focus_handle().tab_stop(true))
            }),
            picking: None,
            problem: None,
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
        self.problem = None;
        self.stop(cx);
        self.keys.test(shown, cx);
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

    fn key(&self, slot: Slot) -> Option<KeyCode> {
        slot.key(self.int(slot.setting()))
    }

    fn portal(&self, cx: &App) -> bool {
        self.now.read(cx).status.backend == Backend::Portal
    }

    fn stop_keys(&mut self, cx: &mut App) {
        if self.picking.take().is_some() {
            self.keys.picking(false, cx);
        }
        if self.shown {
            self.keys.test(false, cx);
        }
    }

    /// Ends the picking, whatever became of it.
    fn stop(&mut self, cx: &mut Context<Self>) {
        if self.picking.take().is_some() {
            self.keys.picking(false, cx);
            cx.notify();
        }
    }

    /// The user picks a key for `slot`: the next one pressed.
    fn pick(&mut self, slot: Slot, cx: &mut Context<Self>) {
        self.stop(cx);
        self.problem = None;
        let captured = if slot == Slot::Talk && !self.portal(cx) {
            // The keyboard is looked at: that sees modifiers and the mouse.
            let Some(key) = self.keys.capture(cx) else {
                return;
            };
            Some(key)
        } else {
            None
        };
        self.keys.picking(true, cx);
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
                    Some(key) => this.picked(slot, key, cx),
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
        let Some(key) = key else {
            return;
        };
        if slot != Slot::Talk && taken(name, cx) {
            self.refuse(Text::new(Key::VoiceKeyTaken).resolve(), cx);
        } else {
            self.picked(slot, key, cx);
        }
    }

    fn refuse(&mut self, why: SharedString, cx: &mut Context<Self>) {
        self.problem = Some(why);
        self.stop(cx);
        cx.notify();
    }

    /// The slot that has `key` already. Push-to-talk ignores the modifiers,
    /// so its key is taken with Ctrl+Shift too.
    fn holder(&self, slot: Slot, key: KeyCode) -> Option<Slot> {
        Slot::ALL
            .into_iter()
            .find(|s| *s != slot && self.key(*s) == Some(key))
    }

    fn picked(&mut self, slot: Slot, key: KeyCode, cx: &mut Context<Self>) {
        if let Some(other) = self.holder(slot, key) {
            let action = Text::new(other.label()).resolve().to_string();
            let why = Text::new(Key::VoiceKeyUsedBy).arg("action", action);
            self.refuse(why.resolve(), cx);
            return;
        }
        if slot == Slot::Talk && self.portal(cx) {
            self.bind(Some(key), cx);
            return;
        }
        self.set(slot.setting(), i64::from(key.vk()));
        self.stop(cx);
        cx.notify();
    }

    /// Asks the desktop for the three keys, push-to-talk with `talk` (or
    /// the one it has).
    fn bind(&mut self, talk: Option<KeyCode>, cx: &mut Context<Self>) {
        let keys = Watched {
            push_to_talk: talk.or_else(|| self.key(Slot::Talk)),
            mute: self.key(Slot::Mute),
            deafen: self.key(Slot::Deafen),
        };
        self.problem = None;
        self.keys.picking(true, cx);
        let answer = self.keys.bind(keys, cx);
        let wait = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Err(e) = answer {
                    let why = match e {
                        BindError::Cancelled => Key::VoiceKeysCancelled,
                        BindError::Failed | BindError::Unsupported => Key::VoiceKeysFailed,
                    };
                    this.problem = Some(Text::new(why).resolve());
                }
                this.stop(cx);
                cx.notify();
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

    fn configure(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        let answer = self.keys.configure(cx);
        cx.spawn(async move |this, cx| {
            if answer.await.is_err() {
                this.update(cx, |this, cx| {
                    this.problem = Some(Text::new(Key::VoiceKeysFailed).resolve());
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        cx.notify();
    }

    /// Back to the key `slot` had at first (push-to-talk, Disconnect and
    /// streamer mode: none), unless another has it now.
    fn reset(&mut self, slot: Slot, cx: &mut Context<Self>) {
        self.stop(cx);
        self.problem = None;
        let code = slot.default_code();
        match slot.key(code) {
            Some(key) => self.picked(slot, key, cx),
            None => self.set(slot.setting(), 0),
        }
        cx.notify();
    }

    /// What the key of `slot` is called, for this page; `between` goes
    /// between the keys of ours.
    fn combo(&self, slot: Slot, between: &str, cx: &App) -> SharedString {
        named(slot, self.key(slot), &self.now.read(cx).status, between)
            .unwrap_or_else(|| Text::new(Key::VoiceKeyNotSet).resolve())
    }

    /// A link under a tile or at the end of a row.
    fn link(
        &self,
        slot: Slot,
        at: usize,
        label: Key,
        enabled: bool,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let end = if at == 0 { "change" } else { "clear" };
        let id = format!("voice-key-{}-{end}", slot.name());
        let sel = id.clone();
        let focus = &self.focus[slot as usize][at];
        div()
            .id(SharedString::from(id))
            .debug_selector(move || sel.clone())
            .px(px(3.))
            .rounded(t.radius.sm)
            .text_size(t.text.sm)
            .text_color(if enabled { c.text_link } else { c.text_faint })
            .when(enabled, |d| {
                d.track_focus(focus)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .focus_visible(move |s| s.bg(c.bg_hover))
                    .on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
            })
            .child(Text::new(label).resolve())
            .into_any_element()
    }

    /// Change and Clear or Reset, or Cancel while its key is being picked.
    fn links(&self, slot: Slot, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if let Some(p) = self.picking.as_ref().filter(|p| p.slot == slot) {
            if p.asked {
                return Vec::new();
            }
            return vec![self.link(slot, 0, Key::Cancel, true, cx, |this, cx| this.stop(cx))];
        }
        let set = self.key(slot).is_some();
        let (change, back) = match slot {
            Slot::Talk => (Key::VoiceKeyChange, Key::VoiceKeyClear),
            Slot::Mute | Slot::Deafen => (Key::VoiceKeyChange, Key::VoiceKeyReset),
            _ if set => (Key::VoiceKeyChange, Key::VoiceKeyClear),
            _ => (Key::VoiceKeySet, Key::VoiceKeyClear),
        };
        let mut links = vec![self.link(slot, 0, change, true, cx, move |this, cx| {
            this.pick(slot, cx);
        })];
        let differs = self.int(slot.setting()) != slot.default_code();
        if differs || !slot.here_only() {
            links.push(self.link(slot, 1, back, differs, cx, move |this, cx| {
                this.reset(slot, cx);
            }));
        }
        links
    }

    /// A big key cap.
    fn cap(&self, slot: Slot, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let picking = self.picking.as_ref().filter(|p| p.slot == slot);
        let text = match picking {
            Some(p) if p.asked => Text::new(Key::VoiceKeyAsking).resolve(),
            Some(_) if slot == Slot::Talk && self.portal(cx) => {
                Text::new(Key::VoiceKeyPressFunction).resolve()
            }
            Some(_) => Text::new(Key::VoiceKeyPress).resolve(),
            None => self.combo(slot, " ", cx),
        };
        let edge = if picking.is_some() {
            c.accent
        } else {
            c.border_control
        };
        div()
            .debug_selector(move || format!("voice-key-{}-cap", slot.name()))
            .max_w_full()
            .px(px(16.))
            .py(px(9.))
            .rounded(t.radius.md)
            .border_1()
            .border_b_3()
            .border_color(edge)
            .bg(c.bg_input)
            .text_color(c.text_normal)
            .map(|d| {
                if picking.is_some() {
                    d.text_size(t.text.sm)
                } else {
                    d.font_family(MONO_FONT).text_size(t.text.lg)
                }
            })
            .truncate()
            .child(text)
            .into_any_element()
    }

    fn tile(&self, slot: Slot, glyph: IconName, down: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let status = &self.now.read(cx).status;
        let portal = status.backend == Backend::Portal;
        let usable = slot != Slot::Talk || status.backend != Backend::None;
        // A key the desktop holds is changed in the desktop's settings.
        let theirs = portal
            && match slot {
                Slot::Mute => status.triggers.mute.is_some() || status.unnamed,
                Slot::Deafen => status.triggers.deafen.is_some() || status.unnamed,
                _ => false,
            };
        let (dot, light, light_text) = match (usable, down) {
            (false, _) => (c.bg_active, Key::VoiceKeyUnavailable, c.text_muted),
            (true, true) => (c.green, Key::VoiceKeyHeld, c.green),
            (true, false) => (c.bg_active, Key::VoiceKeyNotPressed, c.text_muted),
        };
        let links = if usable && !theirs {
            self.links(slot, cx)
        } else {
            Vec::new()
        };
        div()
            .debug_selector(move || format!("voice-key-{}", slot.name()))
            .flex_1()
            .min_w(px(150.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .pt(px(14.))
            .pb(px(12.))
            .rounded(t.radius.md)
            .border_1()
            .border_color(if down { c.green } else { c.border_control })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_size(t.text.sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon(glyph).size(px(15.)).text_color(c.text_muted))
                    .child(marked(Text::new(slot.label()).resolve(), cx)),
            )
            .child(self.cap(slot, cx))
            .child(
                div()
                    .debug_selector(move || {
                        format!(
                            "voice-key-{}-{}",
                            slot.name(),
                            if down { "held" } else { "up" }
                        )
                    })
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_size(t.text.xs)
                    .text_color(light_text)
                    .child(div().flex_none().size(px(8.)).rounded_full().bg(dot))
                    .child(Text::new(light).resolve()),
            )
            .child(
                div()
                    .min_h(px(18.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(links),
            )
            .into_any_element()
    }

    /// Where the keys work, and on a portal how they get there.
    fn intro(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let status = self.now.read(cx).status.clone();
        let portal = status.backend == Backend::Portal;
        let text = match status.backend {
            Backend::Polling => Key::VoiceKeysEverywhere,
            Backend::Portal => Key::VoiceKeysPortal,
            Backend::None => Key::VoiceKeysHereOnly,
        };
        let line = |key: Key| div().child(Text::new(key).resolve());
        let some = status.triggers != Default::default() || status.unnamed;
        let all =
            status.unnamed || (status.triggers.mute.is_some() && status.triggers.deafen.is_some());
        let busy = self.picking.is_some();
        let me = cx.weak_entity();
        let set_up = (portal && !all && !status.refused).then(|| {
            let me = me.clone();
            div().debug_selector(|| "voice-keys-set-up".into()).child(
                Button::new(
                    "voice-keys-set-up",
                    ButtonKind::Secondary,
                    Text::new(Key::VoiceKeysSetUp),
                )
                .small()
                .disabled(busy)
                .on_click(move |_, cx| {
                    me.update(cx, |this, cx| this.bind(None, cx)).ok();
                }),
            )
        });
        let settings = (portal && some && status.can_configure).then(|| {
            div().debug_selector(|| "voice-keys-system".into()).child(
                Button::new(
                    "voice-keys-system",
                    ButtonKind::Secondary,
                    Text::new(Key::VoiceKeysSystem),
                )
                .small()
                .on_click(move |_, cx| {
                    me.update(cx, |this, cx| this.configure(cx)).ok();
                }),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .child(line(text))
            .children((portal && status.refused).then(|| line(Key::VoiceKeysRefused)))
            .children((portal && status.unnamed).then(|| line(Key::VoiceKeysUnnamed)))
            .children((portal && some && !status.can_configure).then(|| line(Key::VoiceKeysWhere)))
            .when(set_up.is_some() || settings.is_some(), |d| {
                d.child(div().flex().gap(px(8.)).children(set_up).children(settings))
            })
            .into_any_element()
    }

    /// The Voice keys section and the call keys.
    pub fn sections(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let held = self.now.read(cx).held;
        let talk_off = self.actions.store().get(registry::INPUT_MODE)
            != Some(SettingValue::Text(registry::PUSH_TO_TALK.into()));
        let tiles = div()
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.intro(cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(self.tile(Slot::Talk, IconName::Mic, held.push_to_talk, cx))
                    .child(self.tile(Slot::Mute, IconName::MicOff, held.mute, cx))
                    .child(self.tile(Slot::Deafen, IconName::HeadphoneOff, held.deafen, cx)),
            )
            .children(self.problem.clone().map(|why| {
                div()
                    .debug_selector(|| "voice-keys-problem".into())
                    .text_size(t.text.xs)
                    .text_color(c.red)
                    .child(why)
            }))
            .children((talk_off && self.key(Slot::Talk).is_some()).then(|| {
                div()
                    .debug_selector(|| "voice-keys-talk-off".into())
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::VoiceKeyTalkOff).resolve())
            }))
            .into_any_element();
        let ms = self.int(registry::PUSH_TO_TALK_RELEASE_MS);
        let release = div()
            .flex()
            .items_center()
            .gap(t.space.s3)
            .child(
                div()
                    .debug_selector(|| "voice-key-release".into())
                    .w(px(180.))
                    .child(self.release.render()),
            )
            .child(
                div()
                    .min_w(px(56.))
                    .text_right()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(
                        Text::new(Key::VoiceKeyMs)
                            .arg("ms", ms.to_string())
                            .resolve(),
                    ),
            );
        let release = row(
            Key::VoiceKeyRelease,
            Some(Text::new(Key::VoiceKeyReleaseDesc).resolve()),
            release,
            cx,
        );
        let mut call = vec![
            self.line(Slot::Disconnect, cx),
            self.line(Slot::Streamer, cx),
        ];
        let shortcuts = crate::keybinds::GROUPS.iter();
        for group in shortcuts.filter(|g| g.title == Key::KeybindsCommunication) {
            call.extend(crate::window::shortcut_rows(group, cx));
        }
        vec![
            section(Key::VoiceKeysHeading, [tiles, release], cx),
            section(Key::KeybindsCommunication, call, cx),
        ]
    }

    /// The row of a key that works only while the app is in front.
    fn line(&self, slot: Slot, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let picking = (self.picking.as_ref()).is_some_and(|p| p.slot == slot);
        let control = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(t.text.sm)
            .text_color(t.colors.text_muted)
            .child(if picking {
                Text::new(Key::VoiceKeyPress).resolve().into_any_element()
            } else if self.key(slot).is_some() {
                crate::pages::key_chip(self.combo(slot, " + ", cx), cx)
            } else {
                Text::new(Key::VoiceKeyNotSet).resolve().into_any_element()
            })
            .children(self.links(slot, cx));
        row(
            slot.label(),
            Some(Text::new(Key::VoiceKeyDisconnectDesc).resolve()),
            control,
            cx,
        )
    }
}
