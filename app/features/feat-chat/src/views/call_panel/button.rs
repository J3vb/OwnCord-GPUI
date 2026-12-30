//! The buttons of a DM's call.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Hsla, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_ui::Theme;
use owncord_ui::kit::{IconName, icon, tooltip};

/// How a button of the call looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    /// No fill until hovered.
    Bare,
    /// The user is in this call.
    Running,
    Plain,
    /// Mute or deafen is on.
    On,
    /// The camera or the screen is on.
    Lit,
    Accept,
    Leave,
    Off,
}

/// Where a button of the call stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Size {
    /// In the header of the conversation.
    Header,
    /// Below the pictures.
    Large,
    /// In the call's one row.
    Row,
}

impl Size {
    /// The width and height, and the size of the icon.
    fn of(self, look: Look) -> (f32, f32, f32) {
        match (self, look) {
            (Self::Header, _) => (28., 28., 18.),
            (Self::Large, Look::Accept | Look::Leave) => (56., 44., 20.),
            (Self::Large, _) => (44., 44., 20.),
            (Self::Row, Look::Leave) => (44., 36., 20.),
            (Self::Row, _) => (36., 36., 20.),
        }
    }
}

/// The ground of a button, that under the pointer, and its icon.
fn colors(look: Look, cx: &App) -> (Hsla, Hsla, Hsla) {
    let c = Theme::of(cx).colors;
    match look {
        Look::Bare => (gpui::transparent_black(), c.bg_hover, c.interactive_normal),
        Look::Running => (c.bg_active, c.bg_active, c.text_positive),
        Look::Plain | Look::Off => (c.bg_active, c.bg_hover, c.text_normal),
        Look::Lit => (c.accent, c.accent_hover, c.on_accent),
        Look::On => (
            c.bg_active.blend(c.red.opacity(0.22)),
            c.bg_hover,
            c.text_danger,
        ),
        Look::Accept => (c.green, c.success_fill, c.on_fill),
        Look::Leave => (c.danger_fill, c.danger_fill_hover, c.on_fill),
    }
}

/// A button of the call. After J3vb/OwnCord (AGPL-3.0)
/// `Client/src/styles/app/dm-call.css` (`.dcp-btn`).
pub(super) fn call_button(
    id: &'static str,
    glyph: IconName,
    label: SharedString,
    look: Look,
    size: Size,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let (.., side) = size.of(look);
    call_face(id, label, look, size, cx).child(icon(glyph).size(px(side)))
}

/// A button of the call without its icon.
pub(super) fn call_face(
    id: &'static str,
    label: SharedString,
    look: Look,
    size: Size,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = Theme::of(cx);
    let (bg, hover, text) = colors(look, cx);
    let (w, h, _) = size.of(look);
    owncord_ui::pressable(div().id(id), cx)
        // Where a press does nothing Tab goes on, but one that was just
        // pressed keeps the keyboard.
        .tab_stop(!matches!(look, Look::Off | Look::Running))
        .debug_selector(move || id.into())
        .flex_none()
        .w(px(w))
        .h(px(h))
        .flex()
        .items_center()
        .justify_center()
        .rounded(if size == Size::Header {
            t.radius.md
        } else {
            px(h / 2.)
        })
        .bg(bg)
        .text_color(text)
        .tooltip(tooltip(label))
        .map(|d| match look {
            Look::Off => d.opacity(0.5),
            Look::Running => d,
            _ => d.cursor_pointer().hover(move |s| s.bg(hover)),
        })
}
