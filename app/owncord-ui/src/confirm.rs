//! A yes/no confirm dialog for the [`OverlayHost`](crate::OverlayHost): a
//! title, one or more lines of text, Cancel and a confirm button. Cancel
//! takes the focus when the dialog opens, so Enter never confirms by
//! accident (UI-03 look; UI-17 Log out).

use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Window, div, px,
};

use crate::kit::{Button, ButtonKind};
use crate::text::{Key, Text};
use crate::theme::Theme;

/// Called when a button is pressed.
pub type OnChoice = Rc<dyn Fn(&mut Window, &mut App)>;

/// The dialog.
pub struct ConfirmDialog {
    id: &'static str,
    title: Text,
    lines: Vec<Text>,
    confirm: Text,
    kind: ButtonKind,
    cancel_focus: FocusHandle,
    cancel_label: Text,
    on_confirm: OnChoice,
    on_cancel: OnChoice,
}

impl ConfirmDialog {
    /// A dialog with element ids under `id` (`{id}-cancel`, `{id}-confirm`).
    #[allow(clippy::too_many_arguments, reason = "a plain constructor")]
    pub fn new(
        id: &'static str,
        title: Text,
        lines: Vec<Text>,
        confirm: Text,
        kind: ButtonKind,
        on_confirm: OnChoice,
        on_cancel: OnChoice,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id,
            title,
            lines,
            confirm,
            kind,
            cancel_focus: cx.focus_handle(),
            cancel_label: Text::new(Key::Cancel),
            on_confirm,
            on_cancel,
        }
    }

    /// Shows a dialog on `host` and focuses its Cancel. Cancel, Escape and
    /// a click outside close it; the confirm button closes it and then
    /// calls `on_confirm`. Each way out gives the focus back to what had it
    /// before, so the screen's own keys work again.
    #[allow(clippy::too_many_arguments, reason = "a plain constructor")]
    pub fn ask(
        host: &Entity<crate::OverlayHost>,
        id: &'static str,
        title: Text,
        lines: Vec<Text>,
        confirm: Text,
        kind: ButtonKind,
        on_confirm: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let back = window.focused(cx);
        let refocus = {
            let back = back.clone();
            move |window: &mut Window, cx: &mut App| {
                if let Some(f) = &back {
                    window.focus(f, cx);
                }
            }
        };
        let close: OnChoice = {
            let (host, refocus) = (host.downgrade(), refocus.clone());
            Rc::new(move |window, cx| {
                host.update(cx, |o, cx| o.close_top(cx)).ok();
                refocus(window, cx);
            })
        };
        let confirmed: OnChoice = {
            let close = Rc::clone(&close);
            Rc::new(move |window, cx| {
                close(window, cx);
                on_confirm(window, cx);
            })
        };
        let dialog = cx.new(|cx| Self::new(id, title, lines, confirm, kind, confirmed, close, cx));
        host.update(cx, |o, cx| {
            o.push(dialog.clone().into(), Some(Box::new(refocus)), window, cx);
        });
        let cancel = dialog.read(cx).cancel_handle();
        window.focus(&cancel, cx);
        dialog
    }

    /// Names the Cancel button `label` ("Keep editing").
    pub fn set_cancel_label(&mut self, label: Text, cx: &mut Context<Self>) {
        self.cancel_label = label;
        cx.notify();
    }

    /// Cancel's focus handle: focus it after pushing the dialog.
    pub fn cancel_handle(&self) -> FocusHandle {
        self.cancel_focus.clone()
    }

    /// Whether Cancel has the focus.
    pub fn cancel_focused(&self, window: &Window) -> bool {
        self.cancel_focus.is_focused(window)
    }
}

impl Render for ConfirmDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (on_confirm, on_cancel) = (Rc::clone(&self.on_confirm), Rc::clone(&self.on_cancel));
        let (cancel_id, confirm_id) = (
            format!("{}-cancel", self.id),
            format!("{}-confirm", self.id),
        );
        let (cancel_sel, confirm_sel) = (cancel_id.clone(), confirm_id.clone());
        div()
            .w(px(440.))
            .p(t.space.s6)
            .rounded(t.radius.lg)
            .bg(t.colors.bg_primary)
            .border_1()
            .border_color(t.colors.border)
            .child(
                div()
                    .mb(t.space.s3)
                    .text_size(t.text.xl)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    .child(self.title.resolve()),
            )
            .children(self.lines.iter().map(|line| {
                div()
                    .mb(t.space.s2)
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(line.resolve())
            }))
            .child(
                div()
                    .mt(t.space.s5)
                    .flex()
                    .justify_end()
                    .gap(t.space.s2)
                    .child(
                        div().debug_selector(move || cancel_sel.clone()).child(
                            Button::new(
                                gpui::SharedString::from(cancel_id),
                                ButtonKind::Secondary,
                                self.cancel_label.clone(),
                            )
                            .track_focus(&self.cancel_focus)
                            .on_click(move |window, cx| on_cancel(window, cx)),
                        ),
                    )
                    .child(
                        div().debug_selector(move || confirm_sel.clone()).child(
                            Button::new(
                                gpui::SharedString::from(confirm_id),
                                self.kind,
                                self.confirm.clone(),
                            )
                            .on_click(move |window, cx| on_confirm(window, cx)),
                        ),
                    ),
            )
    }
}
