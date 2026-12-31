//! The rows of the page: a key button with its links, and fixed keys.

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use owncord_client::keybinds::{KeyAction, Keys};
use owncord_client::platform::global_keys::{Backend, KeysStatus};
use owncord_ui::fonts::mono_font;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};

use super::{Slot, VoiceKeys, named};
use crate::keybinds::{Shortcut, chips, joined};
use crate::pages::{key_chip, row};

impl VoiceKeys {
    /// A line of small text.
    pub(super) fn note(key: Key, cx: &App) -> AnyElement {
        let t = Theme::of(cx);
        div()
            .py(px(4.))
            .text_size(t.text.xs)
            .text_color(t.colors.text_muted)
            .child(crate::search::marked(Text::new(key).resolve(), cx))
            .into_any_element()
    }

    /// `row` with what went wrong under it.
    fn with_problem(&self, slot: Slot, row: AnyElement, cx: &App) -> AnyElement {
        let t = Theme::of(cx);
        let why = (self.problems.iter()).find(|(s, _)| *s == Some(slot));
        div()
            .child(row)
            .children(why.map(|(_, why)| {
                div()
                    .debug_selector(move || format!("voice-key-{}-alert", slot.name()))
                    .pb(px(6.))
                    .text_size(t.text.xs)
                    .text_color(t.colors.text_danger)
                    .child(why.clone())
            }))
            .into_any_element()
    }

    /// The button that shows the key of `slot` and picks another.
    pub(super) fn key_button(&self, slot: Slot, keys: &Keys, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let status = self.now.read(cx).status.clone();
        let held = self.now.read(cx).held;
        let down = match slot {
            Slot::Talk => held.push_to_talk,
            Slot::Mute => held.mute,
            Slot::Deafen => held.deafen,
            Slot::Action(_) => false,
        };
        let usable = slot != Slot::Talk || status.backend != Backend::None;
        let picking = self.picking.as_ref().filter(|p| p.slot == slot);
        let label = match picking {
            Some(p) if p.asked => Text::new(Key::KeybindsPortalWaiting).resolve(),
            Some(_) if slot == Slot::Talk && self.portal(cx) => {
                Text::new(Key::KeybindsPressFunctionKey).resolve()
            }
            Some(_) => Text::new(Key::KeybindsPressKey).resolve(),
            None => named(slot, keys, &status)
                .unwrap_or_else(|| Text::new(Key::VoiceKeyNotSet).resolve()),
        };
        let edge = if picking.is_some() {
            c.accent
        } else if down {
            c.green
        } else {
            c.border_control
        };
        let button = div()
            .id(SharedString::from(format!("voice-key-{}", slot.name())))
            .debug_selector(move || format!("voice-key-{}-change", slot.name()))
            .min_w(px(80.))
            .px(px(8.))
            .py(px(3.))
            .flex()
            .justify_center()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(edge)
            .bg(c.bg_tertiary)
            .font_family(mono_font())
            .text_size(t.text.xs)
            .text_color(if usable { c.text_normal } else { c.text_faint })
            .when(usable, |d| {
                let tip = if slot == Slot::Talk && self.portal(cx) {
                    Key::KeybindsClickThenFunctionKey
                } else {
                    Key::KeybindsClickToSet
                };
                d.tooltip(owncord_ui::kit::tooltip(Text::new(tip).resolve()))
                    .track_focus(&self.focus[slot.index()])
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.bg_hover))
                    .focus_visible(move |s| s.border_color(c.focus_ring))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(slot, cx)))
            })
            .child(label);
        div()
            .debug_selector(move || {
                let state = if down { "held" } else { "up" };
                format!("voice-key-{}-{state}", slot.name())
            })
            .flex_none()
            .child(button)
            .into_any_element()
    }

    /// The row of a key the user picks for `action`: the key, Reset and
    /// Remove.
    pub(super) fn action_row(
        &self,
        action: KeyAction,
        keys: &Keys,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slot = Slot::Action(action);
        let now = keys.of(action);
        let me = cx.weak_entity();
        let reset = Button::new(
            SharedString::from(format!("voice-key-{}-reset", slot.name())),
            ButtonKind::Ghost,
            Text::new(Key::KeybindsResetOne),
        )
        .small()
        .disabled(now == action.first())
        .on_click(move |_, cx| {
            me.update(cx, |this, cx| this.reset(action, cx)).ok();
        });
        let me = cx.weak_entity();
        let remove = Button::icon(
            SharedString::from(format!("voice-key-{}-clear", slot.name())),
            IconName::X,
            Text::new(Key::KeybindsRemoveKey).arg("action", Text::new(slot.label()).resolve()),
        )
        .small()
        .disabled(now.is_none())
        .on_click(move |_, cx| {
            me.update(cx, |this, cx| this.remove(action, cx)).ok();
        });
        let t = *Theme::of(cx);
        let boxed = move || {
            div()
                .rounded(t.radius.sm)
                .border_1()
                .border_color(t.colors.border)
        };
        let control = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.key_button(slot, keys, cx))
            .child(
                boxed()
                    .debug_selector(move || format!("voice-key-{}-reset", slot.name()))
                    .child(reset),
            )
            .child(
                boxed()
                    .debug_selector(move || format!("voice-key-{}-clear", slot.name()))
                    .child(remove),
            );
        self.with_problem(slot, row(slot.label(), None, control, cx), cx)
    }

    /// Mute or deafen among the global shortcuts.
    pub(super) fn global_row(&self, slot: Slot, keys: &Keys, cx: &mut Context<Self>) -> AnyElement {
        let control = self.key_button(slot, keys, cx);
        self.with_problem(slot, row(slot.label(), None, control, cx), cx)
    }

    /// The push-to-talk key, with Clear while it has one.
    pub(super) fn talk_row(&self, keys: &Keys, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.weak_entity();
        let clear = keys.talk.map(|_| {
            let clear = Button::new(
                "voice-key-talk-clear",
                ButtonKind::Secondary,
                Text::new(Key::KeybindsClear),
            )
            .small()
            .on_click(move |_, cx| {
                me.update(cx, |this, cx| this.clear_talk(cx)).ok();
            });
            div()
                .debug_selector(|| "voice-key-talk-clear".into())
                .child(clear)
        });
        let control = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.key_button(Slot::Talk, keys, cx))
            .children(clear);
        self.with_problem(Slot::Talk, row(Slot::Talk.label(), None, control, cx), cx)
    }

    /// The row of a shortcut that shows its keys; `None` while it has none.
    pub(super) fn chip_row(
        shortcut: &Shortcut,
        keys: &Keys,
        status: &KeysStatus,
        cx: &App,
    ) -> Option<AnyElement> {
        use crate::keybinds::Keys as Source;
        let chips: Vec<SharedString> = match shortcut.keys {
            Source::Mute => named(Slot::Mute, keys, status).into_iter().collect(),
            Source::Deafen => named(Slot::Deafen, keys, status).into_iter().collect(),
            source => joined(chips(source, cx))
                .into_iter()
                .map(Into::into)
                .collect(),
        };
        if chips.is_empty() {
            return None;
        }
        let label = shortcut.label;
        let control = div()
            .debug_selector(move || format!("keybind-{label:?}"))
            .flex()
            .items_center()
            .gap(px(4.))
            .children(chips.into_iter().map(|k| key_chip(k, cx)));
        let note = shortcut.note.map(|n| Text::new(n).resolve());
        Some(row(label, note, control, cx))
    }
}
