//! The buttons at a message box's end (UI-125): emoji and Send, and the
//! switches of Text & images that hide what adds emoji and stickers. The
//! stickers are a row of the "+" ([`super::plus_menu`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, Context, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, point, px,
};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Button, Key, Text, Theme};

use super::expressions::{Field, PickerTab};
use super::upload_tray::UploadTray;

/// The room between a message box and the popup over it.
const POPUP_GAP: f32 = 8.;

/// What the user chose about the message box's buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatBar {
    /// Shows the emoji button.
    pub emoji: bool,
    /// Shows the sticker row of the "+".
    pub stickers: bool,
}

impl Global for ChatBar {}

impl Default for ChatBar {
    fn default() -> Self {
        Self {
            emoji: true,
            stickers: true,
        }
    }
}

impl ChatBar {
    /// Puts the choice in effect; every message box follows it.
    pub fn set(self, cx: &mut App) {
        if cx.try_global::<Self>() != Some(&self) {
            cx.set_global(self);
        }
    }

    /// The choice in effect.
    pub(crate) fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    /// The tabs with a button of their own, in order.
    fn tabs(self) -> Vec<PickerTab> {
        [(self.emoji, PickerTab::Emoji)]
            .into_iter()
            .filter_map(|(on, tab)| on.then_some(tab))
            .collect()
    }
}

/// Where the buttons were drawn, for the popup.
pub(super) type Place = Rc<Cell<Bounds<Pixels>>>;

impl UploadTray {
    /// The message box the popup writes to, while it can be written in.
    pub(super) fn field(&self) -> Option<Field> {
        let at = self.at.filter(|_| !self.composer.is_locked())?;
        let end = self.buttons.get();
        Some(Field {
            composer: self.composer.clone(),
            session: at.session,
            message_box: self.message_box.clone(),
            at: point(end.right(), end.top() - px(POPUP_GAP)),
        })
    }

    /// The buttons after the ring, in order.
    pub(super) fn bar_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.composer.is_locked() {
            return Vec::new();
        }
        let mut buttons: Vec<_> = (ChatBar::get(cx).tabs().into_iter())
            .map(|tab| self.tab_button(tab, cx))
            .collect();
        buttons.push(self.send_button(cx));
        buttons
    }

    /// Opens the popup on `tab`.
    pub(super) fn open_tab(
        tab: PickerTab,
        cx: &Context<Self>,
    ) -> impl Fn(&mut Window, &mut App) + 'static + use<> {
        let me = cx.entity().downgrade();
        move |window: &mut Window, cx: &mut App| {
            let Some((shell, field)) = me
                .read_with(cx, |t, _| Some((t.shell.clone(), t.field()?)))
                .ok()
                .flatten()
            else {
                return;
            };
            shell
                .update(cx, |s, cx| s.open_expressions(field, tab, window, cx))
                .ok();
        }
    }

    /// The button that opens the popup on `tab`.
    fn tab_button(&self, tab: PickerTab, cx: &mut Context<Self>) -> AnyElement {
        let (name, glyph, label) = match tab {
            PickerTab::Stickers => ("sticker-button", IconName::Sticker, Key::ComposerStickers),
            PickerTab::Emoji => (
                "emoji-button",
                IconName::FaceSlightlySmiling,
                Key::ComposerEmoji,
            ),
        };
        let name = self.name(name);
        let (id, selector) = (SharedString::from(name.clone()), name);
        div()
            .debug_selector(move || selector)
            .child(
                Button::icon(id, glyph, Text::new(label))
                    .small()
                    .on_click(Self::open_tab(tab, cx)),
            )
            .into_any_element()
    }

    /// Sends as Enter does; grey while there is nothing to send. A press
    /// leaves the focus in the message box.
    fn send_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = Theme::of(cx).colors;
        let ready = self.ready(cx);
        let name = self.name("send-button");
        div()
            .id(SharedString::from(name.clone()))
            .debug_selector(move || name)
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(Theme::of(cx).radius.sm)
            .text_color(if ready { c.accent } else { c.interactive_muted })
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .tooltip(tooltip(Text::new(Key::ComposerSend).resolve()))
            .when(ready, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(c.bg_hover))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.composer.focus(window, cx);
                        this.composer.submit(cx);
                    }))
            })
            .child(icon(IconName::SendHorizontal).size(px(16.)))
            .into_any_element()
    }

    /// Whether there is anything to send.
    pub(super) fn ready(&self, cx: &App) -> bool {
        !self.composer.value(cx).trim().is_empty() || self.has_files(cx)
    }

    /// Draws the box again when what Send says about it changed.
    pub(super) fn follow_ready(&mut self, cx: &mut Context<Self>) {
        let ready = self.ready(cx);
        if ready != std::mem::replace(&mut self.was_ready, ready) {
            cx.notify();
        }
    }
}

/// Notes where the buttons are.
pub(super) fn note_place(place: &Place) -> impl IntoElement + use<> {
    let place = Rc::clone(place);
    canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| {})
        .absolute()
        .size_full()
}
