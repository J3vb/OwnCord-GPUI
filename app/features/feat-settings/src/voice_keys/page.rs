//! The page's sections, in the current client's order.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, div, px,
};
use owncord_client::SettingValue;
use owncord_client::keybinds::Keys;
use owncord_client::platform::APP_ID;
use owncord_client::platform::global_keys::{Backend, KeysStatus};
use owncord_client::settings::registry;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};

use super::{Slot, VoiceKeys};
use crate::keybinds::{GROUPS, Keys as Source, ShortcutGroup};
use crate::pages::section;

impl VoiceKeys {
    /// The page.
    pub fn sections(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let keys = self.saved();
        let status = self.now.read(cx).status.clone();
        let mut page = vec![self.voice_input(&keys, &status, cx)];
        let [navigation, communication, messages] = GROUPS else {
            return page;
        };
        page.push(self.group(navigation, &keys, &status, Vec::new(), cx));
        let mut notes = vec![
            Self::note(Key::KeybindsVoiceHint, cx),
            Self::note(Key::KeybindsLayoutNote, cx),
        ];
        if status.backend == Backend::Portal {
            notes.push(Self::note(Key::KeybindsPortalPriority, cx));
        }
        page.push(self.group(communication, &keys, &status, notes, cx));
        page.push(match status.backend {
            Backend::Portal => self.portal_section(&status, cx),
            backend => self.global_section(backend, &keys, cx),
        });
        let notes = vec![Self::note(Key::KeybindsFormatHint, cx)];
        page.push(self.group(messages, &keys, &status, notes, cx));
        page.push(self.reset_all_button(cx));
        page
    }

    /// One group of [`GROUPS`], with `notes` under its rows.
    fn group(
        &self,
        group: &ShortcutGroup,
        keys: &Keys,
        status: &KeysStatus,
        notes: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        for shortcut in group.rows {
            match shortcut.keys {
                Source::Chosen(action) => rows.push(self.action_row(action, keys, cx)),
                _ => rows.extend(Self::chip_row(shortcut, keys, status, cx)),
            }
        }
        if !notes.is_empty() {
            rows.push(div().children(notes).into_any_element());
        }
        section(group.title, rows, cx)
    }

    fn voice_input(&self, keys: &Keys, status: &KeysStatus, cx: &mut Context<Self>) -> AnyElement {
        let hint = match status.backend {
            Backend::Polling => Key::KeybindsTalkHint,
            Backend::Portal => Key::KeybindsTalkPortalHint,
            Backend::None => Key::KeybindsTalkUnsupported,
        };
        let key = div()
            .child(self.talk_row(keys, cx))
            .child(Self::note(hint, cx))
            .into_any_element();
        let ms = self.int(registry::PUSH_TO_TALK_RELEASE_MS);
        let t = *Theme::of(cx);
        let slider = div()
            .flex()
            .items_center()
            .gap(t.space.s3)
            .child(
                div()
                    .debug_selector(|| "voice-key-release".into())
                    .flex_1()
                    .child(self.release.render()),
            )
            .child(
                div()
                    .min_w(px(56.))
                    .text_right()
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(
                        Text::new(Key::KeybindsReleaseMs)
                            .arg("ms", ms.to_string())
                            .resolve(),
                    ),
            );
        let label = Text::new(Key::KeybindsReleaseDelay).resolve();
        let release = div()
            .py(t.space.s2)
            .flex()
            .flex_col()
            .gap(t.space.s2)
            .child(
                div()
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.text_muted)
                    .child(crate::search::marked(label.to_uppercase().into(), cx)),
            )
            .child(slider)
            .into_any_element();
        let mut rows = vec![key, release];
        let talk = SettingValue::Text(registry::PUSH_TO_TALK.into());
        if self.actions.store().get(registry::INPUT_MODE) != Some(talk) {
            rows.push(
                div()
                    .debug_selector(|| "voice-keys-talk-off".into())
                    .child(Self::note(Key::KeybindsTalkModeOff, cx))
                    .into_any_element(),
            );
        }
        section(Key::KeybindsVoiceInput, rows, cx)
    }

    /// Mute and deafen where the keyboard is looked at.
    fn global_section(&self, backend: Backend, keys: &Keys, cx: &mut Context<Self>) -> AnyElement {
        let rows = if backend == Backend::None {
            vec![Self::note(Key::KeybindsGlobalUnsupported, cx)]
        } else {
            vec![
                Self::note(Key::KeybindsGlobalHint, cx),
                self.global_row(Slot::Mute, keys, cx),
                self.global_row(Slot::Deafen, keys, cx),
            ]
        };
        section(Key::KeybindsGlobal, rows, cx)
    }

    /// Mute, deafen and push-to-talk through the desktop's portal.
    fn portal_section(&self, status: &KeysStatus, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let triggers = &status.triggers;
        let asked = self.picking.as_ref().is_some_and(|p| p.asked);
        let unbound = triggers.mute.is_none() || triggers.deafen.is_none();
        let bound = *triggers != Default::default() || status.unnamed;
        let me = cx.weak_entity();
        let set_up = (unbound && !status.unnamed).then(|| {
            let me = me.clone();
            let button = Button::new(
                "voice-keys-set-up",
                ButtonKind::Secondary,
                Text::new(Key::KeybindsPortalSetUp),
            )
            .small()
            .disabled(asked)
            .on_click(move |_, cx| {
                me.update(cx, |this, cx| this.bind(None, None, cx)).ok();
            });
            div()
                .debug_selector(|| "voice-keys-set-up".into())
                .child(button)
        });
        let change = (bound && status.can_configure).then(|| {
            let button = Button::new(
                "voice-keys-system",
                ButtonKind::Secondary,
                Text::new(Key::KeybindsPortalChange),
            )
            .small()
            .on_click(move |_, cx| {
                me.update(cx, |this, cx| this.configure(cx)).ok();
            });
            div()
                .debug_selector(|| "voice-keys-system".into())
                .child(button)
        });
        let line = |text: gpui::SharedString| {
            div()
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(text)
        };
        let words = |key: Key| line(Text::new(key).resolve());
        let problem = (self.problems.iter()).find(|(slot, _)| slot.is_none());
        let body = div()
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(words(Key::KeybindsPortalHint))
            .child(div().flex().gap(px(8.)).children(set_up).children(change))
            .children((bound && !status.can_configure).then(|| words(Key::KeybindsPortalWhere)))
            .children(status.unnamed.then(|| {
                let text = Text::new(Key::KeybindsPortalUnnamed).arg("app", APP_ID);
                line(text.resolve())
            }))
            .children(status.refused.then(|| words(Key::KeybindsPortalRefused)))
            .children(problem.map(|(_, why)| {
                div()
                    .debug_selector(|| "voice-keys-problem".into())
                    .text_size(t.text.xs)
                    .text_color(t.colors.text_danger)
                    .child(why.clone())
            }));
        section(Key::KeybindsGlobal, [body.into_any_element()], cx)
    }

    fn reset_all_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.weak_entity();
        let button = Button::new(
            "voice-key-reset-all",
            ButtonKind::Secondary,
            Text::new(Key::KeybindsResetAll),
        )
        .on_click(move |_, cx| {
            me.update(cx, |this, cx| this.reset_all(cx)).ok();
        });
        div()
            .flex()
            .child(
                div()
                    .debug_selector(|| "voice-key-reset-all".into())
                    .child(button),
            )
            .into_any_element()
    }
}
