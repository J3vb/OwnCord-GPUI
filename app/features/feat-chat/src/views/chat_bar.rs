//! The buttons at a message box's end (UI-125): emoji, GIFs and Send, and the
//! switches of Text & images that hide what adds GIFs, emoji and stickers. The
//! stickers are a row of the "+" ([`super::plus_menu`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, Context, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, point, px,
};
use owncord_client::types::SessionId;
use owncord_services::GifDesk;
use owncord_ui::components::key_chip;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Button, Key, Text, Theme, pressable};

use super::expressions::{Field, PickerTab};
use super::upload_tray::UploadTray;

/// The side of a button in the message box, and of its icon.
pub(super) const TOOL: (f32, f32) = (36., 20.);

/// The room between a message box and the popup over it.
/// Room for the popup's arrow between it and the buttons.
const POPUP_GAP: f32 = 10.;

/// What the user chose about the message box's buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatBar {
    /// Shows the emoji button.
    pub emoji: bool,
    /// Shows the sticker row of the "+".
    pub stickers: bool,
    /// Shows the GIF button.
    pub gifs: bool,
    /// Shows "Create a poll" in the "+".
    pub polls: bool,
    /// Shows the microphone button.
    pub voice: bool,
    /// A picked GIF goes out at once instead of waiting in the box.
    pub send_gifs_at_once: bool,
}

impl Global for ChatBar {}

impl Default for ChatBar {
    fn default() -> Self {
        Self {
            emoji: true,
            stickers: true,
            gifs: true,
            polls: true,
            voice: true,
            send_gifs_at_once: false,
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
    fn tabs(self, cx: &App) -> Vec<PickerTab> {
        let gifs = self.gifs && GifDesk::get(cx).is_some();
        [(self.emoji, PickerTab::Emoji), (gifs, PickerTab::Gifs)]
            .into_iter()
            .filter_map(|(on, tab)| on.then_some(tab))
            .collect()
    }
}

/// The height a window needs for the keys under the message box, in pixels.
const HINTS_FROM: f32 = 560.;

/// Where the buttons were drawn, for the popup.
pub(super) type Place = Rc<Cell<Bounds<Pixels>>>;

impl UploadTray {
    /// The message box the popup writes to, while it can be written in.
    pub(super) fn field(&self) -> Option<Field> {
        let at = self.at.filter(|_| !self.composer.is_locked())?;
        let end = self.buttons.get();
        let emoji = self.emoji_at.get();
        let button = (emoji.size.width > px(0.)).then_some(emoji);
        // Over the emoji button, or at the box's end where it is switched off.
        let x = button.map_or_else(|| end.right(), |b| b.center().x);
        Some(Field {
            composer: self.composer.clone(),
            session: at.session,
            message_box: self.message_box.clone(),
            at: point(x, end.top() - px(POPUP_GAP)),
            button,
        })
    }

    /// The buttons that open the popup, in order.
    pub(super) fn bar_buttons(
        &self,
        session: SessionId,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // The emoji button notes its place again when it is drawn.
        self.emoji_at.set(Bounds::default());
        if self.composer.is_locked() {
            return Vec::new();
        }
        (ChatBar::get(cx).tabs(cx).into_iter())
            .map(|tab| self.tab_button(session, tab, cx))
            .collect()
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

    /// The button that opens the popup on `tab`; the GIFs' is off, and says
    /// why, on a server that offers none.
    fn tab_button(&self, session: SessionId, tab: PickerTab, cx: &mut Context<Self>) -> AnyElement {
        let (name, glyph, label) = match tab {
            PickerTab::Gifs => {
                let name = self.name("gif-button");
                let id = SharedString::from(name.clone());
                let offered = GifDesk::offered(session, cx);
                return gif_button(id, name, offered, Self::open_tab(tab, cx), cx);
            }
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
            .relative()
            .when(tab == PickerTab::Emoji, |d| {
                d.child(note_place(&self.emoji_at))
            })
            .debug_selector(move || selector)
            .child(
                Button::tool(id, glyph, Text::new(label), TOOL, cx)
                    .on_click(Self::open_tab(tab, cx)),
            )
            .into_any_element()
    }

    /// Sends as Enter does; orange under the main chat, unless a call is
    /// beside it. A press leaves the focus in the message box.
    pub(super) fn send_button(&self, main: bool, cx: &Context<Self>) -> AnyElement {
        let (c, layout) = (Theme::of(cx).colors, Theme::of(cx).layout);
        let name = self.name("send-button");
        let button = pressable(div().id(SharedString::from(name.clone())), cx)
            .debug_selector(move || name)
            .flex_none()
            .size(layout.row(px(TOOL.0)))
            .flex()
            .items_center()
            .justify_center()
            .rounded(Theme::of(cx).radius.sm)
            .cursor_pointer()
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .tooltip(tooltip(Text::new(Key::ComposerSend).resolve()))
            .on_click(cx.listener(|this, _, window, cx| {
                this.composer.focus(window, cx);
                this.composer.submit(cx);
            }))
            .child(icon(IconName::Send).size(px(TOOL.1)));
        if main {
            (button.bg(c.accent).text_color(c.on_accent)).hover(move |s| s.bg(c.accent_hover))
        } else {
            (button.text_color(c.text_muted))
                .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
        }
        .into_any_element()
    }
}

/// The keys that send and start a new line, in the room under the main
/// chat's message box. Low windows and touch screens go without, as in the
/// current client.
pub(super) fn key_hints(window: &Window, cx: &App) -> Option<AnyElement> {
    if Theme::of(cx).layout.touch || window.viewport_size().height <= px(HINTS_FROM) {
        return None;
    }
    let t = *Theme::of(cx);
    let c = t.colors;
    let hint = |keys: Key, does: Key| {
        div()
            .flex()
            .items_center()
            .gap(t.space.s1)
            .child(
                key_chip(Text::new(keys).resolve(), cx)
                    .px(px(5.))
                    .py_0()
                    .border_color(c.border_control)
                    .text_size(t.text.xxs)
                    .text_color(c.text_muted),
            )
            .child(Text::new(does).resolve())
    };
    Some(
        div()
            .debug_selector(|| "composer-keys".into())
            .absolute()
            .bottom_0()
            .right(t.space.s4)
            .h(px(18.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .whitespace_nowrap()
            .text_size(t.text.xxs)
            .line_height(px(13.))
            .text_color(c.text_muted)
            .child(hint(Key::ComposerKeyEnter, Key::ComposerKeysSend))
            .child(hint(Key::ComposerKeyShiftEnter, Key::ComposerKeysNewLine))
            .into_any_element(),
    )
}

/// Notes where the buttons are.
pub(super) fn note_place(place: &Place) -> impl IntoElement + use<> {
    let place = Rc::clone(place);
    canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| {})
        .absolute()
        .size_full()
}

/// The GIF button, a word as in the current client.
fn gif_button(
    id: SharedString,
    selector: String,
    offered: bool,
    open: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let (color, tip) = if offered {
        (c.text_muted, Key::ComposerGif)
    } else {
        (c.interactive_muted, Key::GifDisabled)
    };
    div()
        .id(id)
        .debug_selector(move || selector)
        .size(t.layout.row(px(TOOL.0)))
        .flex()
        .items_center()
        .justify_center()
        .rounded(t.radius.sm)
        .text_color(color)
        // A picture of a word, in a button of a fixed size.
        .text_size(px(18.))
        .line_height(px(20.))
        .tooltip(tooltip(Text::new(tip).resolve()))
        .when(offered, |d| {
            pressable(d, cx)
                .cursor_pointer()
                .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
                .on_click(move |_, window, cx| open(window, cx))
        })
        .child(Text::new(Key::ComposerGif).resolve())
        .into_any_element()
}
