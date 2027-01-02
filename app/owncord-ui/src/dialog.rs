//! What a dialog with a form is built from, with the look of the current
//! client's (J3vb/OwnCord `Client/src/styles/login.css` `.modal`): showing it
//! on the
//! [`OverlayHost`], closing it when its request answers, and the box, lines
//! and buttons they share. The host traps Tab, takes Escape and a click on
//! the scrim, and gives the focus back.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, AnyWindowHandle, App, ElementId, Entity, EntityId, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::base::FocusTrapElement as _;

use crate::kit::{Button, ButtonKind, IconName};
use crate::overlay::{OVERLAY_CONTEXT, OverlayHost};
use crate::scroll_bar::{Bar, WithBar as _};
use crate::text::{Key, Text};
use crate::theme::ThemeTokens;
use crate::toast::{Toast, ToastKind};

/// The button that goes ahead does nothing this soon after a dialog opened: a
/// key or a click meant for what was there before may land on it.
pub const SETTLE: Duration = Duration::from_millis(500);

/// From here on [`room_line`] counts down.
const ROOM_SHOWN: i64 = 200;

/// Shows `view` on `host` as a dialog that Escape and a click on the scrim
/// close.
pub fn present<V: Render>(
    host: &Entity<OverlayHost>,
    view: &Entity<V>,
    window: &mut Window,
    cx: &mut App,
) {
    host.update(cx, |o, cx| {
        o.push(view.clone().into(), Some(Box::new(|_, _| {})), window, cx);
    });
}

/// [`present`] for a dialog the user types in: a click beside it leaves it
/// open, since what was typed is worth more than a stray click. Escape
/// closes it.
pub fn present_form<V: Render>(
    host: &Entity<OverlayHost>,
    view: &Entity<V>,
    window: &mut Window,
    cx: &mut App,
) {
    present(host, view, window, cx);
    host.update(cx, |o, _| o.keep_on_scrim());
}

/// Closes the dialog `view`, and that one only, once the current update is
/// over (the answer of a request comes from anywhere).
pub fn close_later(
    host: &WeakEntity<OverlayHost>,
    view: EntityId,
    window: AnyWindowHandle,
    cx: &mut App,
) {
    let host = host.clone();
    cx.defer(move |cx| {
        drop(window.update(cx, |_, window, cx| {
            drop(host.update(cx, |o, cx| o.close(view, window, cx)));
        }));
    });
}

/// Whether `window` itself is closed, as it is in the tray, and not only a
/// dialog in it. For a dialog that is released: what the user wrote in it is
/// kept then (D-521).
pub fn window_closed(window: AnyWindowHandle, cx: &App) -> bool {
    !cx.windows().contains(&window)
}

/// Says a refusal as a toast when the dialog that asked was closed before the
/// answer came (`told`, the update of its entity, failed): nothing else does.
pub fn tell_if_closed<T>(told: &gpui::Result<T>, refusal: Option<Text>, cx: &mut App) {
    if let (Err(_), Some(why)) = (told, refusal) {
        Toast::new(ToastKind::Error, why).show(cx);
    }
}

/// `body` over the whole window, for what is drawn outside an
/// [`OverlayHost`]: what is behind takes no click, and Tab stays inside
/// once `focus` has the focus. The shortcuts of what is behind rest, as
/// under any overlay.
pub fn modal(
    t: &ThemeTokens,
    id: &'static str,
    focus: &FocusHandle,
    body: impl IntoElement,
) -> AnyElement {
    div()
        .key_context(OVERLAY_CONTEXT)
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(t.colors.bg_overlay)
        .child(
            div()
                .id(id)
                .max_w_full()
                .max_h_full()
                .overflow_y_scroll()
                .child(body)
                .with_bar(Bar::Page),
        )
        .focus_trap(id, focus)
        .into_any_element()
}

/// The panel of a popup at a point (a menu, a picker, a result list): not
/// clicked through, so what is under it takes nothing.
pub fn popup(t: &ThemeTokens) -> gpui::Div {
    div()
        .occlude()
        .rounded(t.radius.md)
        .bg(t.colors.bg_secondary)
        .border_1()
        .border_color(t.colors.border)
        .shadow_lg()
}

/// The dialog's box, empty. A window narrower than it narrows it.
pub fn card(t: &ThemeTokens) -> gpui::Div {
    div()
        .w(px(440.))
        .max_w_full()
        .pt(t.space.s5)
        .px(t.space.s6)
        .pb(t.space.s6)
        .rounded(t.radius.md)
        .bg(t.colors.bg_primary)
        .shadow_lg()
}

/// The dialog's heading.
pub fn title(t: &ThemeTokens, text: Text) -> gpui::Div {
    div()
        .mb(t.space.s5)
        .text_size(t.text.xl)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.header_primary)
        .child(text.resolve())
}

/// The box with its heading, for the rows under it.
pub fn frame(t: &ThemeTokens, heading: Text) -> gpui::Div {
    card(t).child(title(t, heading))
}

/// [`title`] with a close button at its right.
pub fn closable_title(
    t: &ThemeTokens,
    text: Text,
    id: impl Into<ElementId>,
    close: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    let button = Button::icon(id, IconName::X, Text::new(Key::AccountSecurityClose))
        .small()
        .on_click(move |window, cx| close(window, cx));
    div()
        .mb(t.space.s5)
        .flex()
        .items_center()
        .gap(t.space.s3)
        .child(title(t, text).mb_0().flex_1().min_w_0())
        .child(button)
}

/// A muted line of help.
pub fn help(t: &ThemeTokens, text: Text) -> gpui::Div {
    div()
        .mb(t.space.s2)
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        .child(text.resolve())
}

/// The label over a field, in capitals, with how much of the most it holds.
pub fn field_label(t: &ThemeTokens, text: Key, count: Option<(usize, usize)>) -> gpui::Div {
    let c = t.colors;
    div()
        .mb(t.space.s2)
        .flex()
        .justify_between()
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(c.text_muted)
        .child(Text::new(text).resolve().to_uppercase())
        .children(count.map(|(now, most)| {
            div()
                .font_weight(FontWeight::NORMAL)
                .when(now > most, |d| d.text_color(c.text_danger))
                .child(format!("{now}/{most}"))
        }))
}

/// The refusal line, under the field.
pub fn error_line(t: &ThemeTokens, id: &'static str, text: Text) -> gpui::Div {
    div()
        .debug_selector(move || id.into())
        .mt(t.space.s2)
        .text_size(t.text.sm)
        .text_color(t.colors.text_danger)
        .child(text.resolve())
}

/// Under a field that takes a limited number of characters, once `left` of
/// them is few: how many still fit, or how many are too many.
pub fn room_line(t: &ThemeTokens, id: &'static str, left: i64) -> Option<gpui::Div> {
    let (key, color) = match left {
        ..=-2 => (Key::ComposerTooLong, t.colors.text_danger),
        -1 => (Key::ComposerTooLongOne, t.colors.text_danger),
        1 => (Key::ComposerRoomOne, t.colors.text_muted),
        0..=ROOM_SHOWN => (Key::ComposerRoom, t.colors.text_muted),
        _ => return None,
    };
    let count = left.unsigned_abs().to_string();
    let line = div()
        .debug_selector(move || id.into())
        .mt(t.space.s1)
        .text_size(t.text.sm)
        .text_color(color)
        .child(Text::new(key).arg("count", count).resolve());
    Some(line)
}

/// Cancel and the main button, right-aligned.
pub fn buttons(
    t: &ThemeTokens,
    id: &'static str,
    confirm: Text,
    enabled: bool,
    busy: bool,
    on_cancel: impl Fn(&mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    let confirm = (ButtonKind::Primary, confirm);
    buttons_of(t, id, confirm, enabled, busy, on_cancel, on_confirm)
}

/// [`buttons`] with the style of the main button, for a change that takes
/// something away.
pub fn buttons_of(
    t: &ThemeTokens,
    id: &'static str,
    (kind, confirm): (ButtonKind, Text),
    enabled: bool,
    busy: bool,
    on_cancel: impl Fn(&mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    let labels = (Text::new(Key::Cancel), kind, confirm);
    let how = How::default();
    row(t, id, labels, (enabled, busy), how, on_cancel, on_confirm)
}

/// The button of a dialog that does something to somebody. Enter in a field
/// gives it the keyboard and does nothing more, however long the key is held:
/// the next press is the one that acts.
#[derive(Clone, Debug)]
pub struct ActButton {
    focus: FocusHandle,
    /// The Enter that left the field is still down.
    down: Rc<Cell<bool>>,
}

impl ActButton {
    /// The button of a new dialog.
    pub fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            down: Rc::default(),
        }
    }

    /// Enter was pressed in a field.
    pub fn enter(&self, window: &mut Window, cx: &mut App) {
        self.down.set(true);
        window.focus(&self.focus, cx);
    }

    /// `dialog`, in which a held Enter does not press the button.
    pub fn guard(&self, dialog: gpui::Div) -> gpui::Div {
        let (down, up) = (Rc::clone(&self.down), Rc::clone(&self.down));
        dialog
            .capture_key_down(move |ev, _, cx| {
                if ev.keystroke.key == "enter" && down.get() {
                    cx.stop_propagation();
                }
            })
            .capture_key_up(move |ev, _, _| {
                if ev.keystroke.key == "enter" {
                    up.set(false);
                }
            })
    }
}

/// [`buttons_of`] with an [`ActButton`]. With `stays`, the dialog waits for
/// its answer, so Cancel rests as well.
pub fn buttons_of_act(
    t: &ThemeTokens,
    id: &'static str,
    (kind, confirm): (ButtonKind, Text),
    (busy, stays): (bool, bool),
    act: &ActButton,
    on_cancel: impl Fn(&mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    let labels = (Text::new(Key::Cancel), kind, confirm);
    let how = How {
        confirm_focus: Some(&act.focus),
        cancel_off: busy && stays,
        ..How::default()
    };
    row(t, id, labels, (true, busy), how, on_cancel, on_confirm)
}

/// [`buttons`] of a question that opens with the keyboard on Cancel, through
/// `cancel`.
pub fn buttons_from_cancel(
    t: &ThemeTokens,
    id: &'static str,
    confirm: Text,
    (enabled, busy): (bool, bool),
    cancel: &FocusHandle,
    on_cancel: impl Fn(&mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    let labels = (Text::new(Key::Cancel), ButtonKind::Primary, confirm);
    let how = How {
        cancel_focus: Some(cancel),
        ..How::default()
    };
    row(t, id, labels, (enabled, busy), how, on_cancel, on_confirm)
}

/// [`buttons`] with a name of its own for the first one too, such as Done
/// where there is nothing left to cancel.
pub fn named_buttons(
    t: &ThemeTokens,
    id: &'static str,
    (cancel, confirm): (Text, Text),
    enabled: bool,
    busy: bool,
    on_cancel: impl Fn(&mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    let labels = (cancel, ButtonKind::Primary, confirm);
    let how = How::default();
    row(t, id, labels, (enabled, busy), how, on_cancel, on_confirm)
}

/// What is special about a pair of buttons.
#[derive(Default)]
pub(crate) struct How<'a> {
    pub(crate) cancel_focus: Option<&'a FocusHandle>,
    pub(crate) confirm_focus: Option<&'a FocusHandle>,
    pub(crate) cancel_off: bool,
}

/// The strip at the foot of a [`card`], out to its edges, for its buttons.
pub fn footer(t: &ThemeTokens) -> gpui::Div {
    div()
        .mt(t.space.s5)
        .mx(-t.space.s6)
        .mb(-t.space.s6)
        .px(t.space.s6)
        .py(t.space.s4)
        .flex()
        .justify_end()
        .items_center()
        .gap(t.space.s2)
        .rounded_b(t.radius.md)
        .bg(t.colors.bg_secondary)
}

pub(crate) fn row(
    t: &ThemeTokens,
    id: &'static str,
    (cancel, kind, confirm): (Text, ButtonKind, Text),
    (enabled, busy): (bool, bool),
    how: How<'_>,
    on_cancel: impl Fn(&mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    let (cancel_id, confirm_id) = (format!("{id}-cancel"), format!("{id}-confirm"));
    let (cancel_sel, confirm_sel) = (cancel_id.clone(), confirm_id.clone());
    footer(t)
        .child(
            div().debug_selector(move || cancel_sel.clone()).child(
                Button::new(SharedString::from(cancel_id), ButtonKind::Ghost, cancel)
                    .label_color(t.colors.text_muted)
                    .when_some(how.cancel_focus, Button::track_focus)
                    .disabled(how.cancel_off)
                    .on_click(on_cancel),
            ),
        )
        .child(
            div().debug_selector(move || confirm_sel.clone()).child(
                Button::new(SharedString::from(confirm_id), kind, confirm)
                    .when_some(how.confirm_focus, Button::track_focus)
                    .disabled(!enabled || busy)
                    .loading(busy)
                    .on_click(on_confirm),
            ),
        )
}
