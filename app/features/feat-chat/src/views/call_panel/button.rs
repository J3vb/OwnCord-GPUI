//! The round buttons of a DM's call, and the Call button of its header.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Entity, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{DmCallView, ViewModels};

use crate::ChatActions;
use crate::views::{call_card, dm_waiting};

/// The Call button of a DM's header: calls, or joins a call that runs. It is
/// green and does nothing while the user is in the call.
pub(in crate::views) fn call_header_button(
    id: &'static str,
    models: &Entity<ViewModels>,
    chat: &Rc<dyn ChatActions>,
    (session, dm): (SessionId, ChannelId),
    cx: &App,
) -> AnyElement {
    let m = models.read(cx);
    let view = m.dm_call(session, dm, cx);
    let (label, look, start) = match view {
        DmCallView::None => (Key::CallStart, Look::Bare, true),
        DmCallView::Live { .. } => (Key::CallJoin, Look::Bare, false),
        DmCallView::Incoming(_) => (Key::CallAcceptLong, Look::Bare, false),
        _ => (Key::CallRunning, Look::Running, false),
    };
    let ready = call_card::may_join(m, session, dm, cx);
    let label = Text::new(label).resolve();
    let label = match dm_waiting::waits_for(m, session, dm, cx).filter(|_| start) {
        Some(name) => Text::new(Key::DmWaitingCall)
            .arg("action", label)
            .arg("name", name)
            .resolve(),
        None => label,
    };
    let look = if ready || look == Look::Running {
        look
    } else {
        Look::Off
    };
    let (models, chat) = (models.clone(), Rc::clone(chat));
    call_button(id, IconName::Phone, label, look, Size::Header, cx)
        .when(look == Look::Bare, |d| {
            d.on_click(move |_, _, cx| {
                if !call_card::may_join(models.read(cx), session, dm, cx) {
                    return;
                }
                if start {
                    chat.start_call(session, dm, cx);
                } else {
                    chat.answer_call(session, dm, cx);
                }
            })
        })
        .into_any_element()
}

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
            (Self::Header, _) => (32., 32., 15.),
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
    let t = Theme::of(cx);
    let (bg, hover, text) = colors(look, cx);
    let (w, h, side) = size.of(look);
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
        .child(icon(glyph).size(px(side)))
}
