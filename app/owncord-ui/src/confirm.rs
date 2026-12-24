//! A yes/no confirm dialog for the [`OverlayHost`](crate::OverlayHost): a
//! title, one or more lines of text, Cancel and a confirm button. Cancel
//! takes the focus when the dialog opens, so Enter never confirms by
//! accident (UI-03 look; UI-17 Log out).

use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div,
};

use crate::dialog::frame;
use crate::kit::{Button, ButtonKind};
use crate::text::{Key, Text};
use crate::theme::Theme;

/// Asks before the saved server shown as `name` leaves this app; `open` when
/// it is signed in to.
pub fn ask_remove_server(
    host: &Entity<crate::OverlayHost>,
    name: SharedString,
    open: bool,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ConfirmDialog> {
    ConfirmDialog::ask(
        host,
        "remove-server",
        Question::remove_server(name, open),
        ButtonKind::Danger,
        on_confirm,
        window,
        cx,
    )
}

/// Called when a button is pressed.
pub type OnChoice = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a dialog says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// The heading.
    pub title: Text,
    /// The lines under it.
    pub lines: Vec<Text>,
    /// The button that does it.
    pub confirm: Text,
}

impl Question {
    /// A question with one line.
    #[must_use]
    pub fn new(title: Text, line: Text, confirm: Key) -> Self {
        Self {
            title,
            lines: vec![line],
            confirm: Text::new(confirm),
        }
    }

    /// Whether to take the saved server `name` out of the app; `open` when
    /// it is signed in to.
    #[must_use]
    pub fn remove_server(name: SharedString, open: bool) -> Self {
        let body = Text::new(Key::ServersRemoveBody).arg("name", name);
        let tab = open.then(|| Text::new(Key::ServersRemoveOpen));
        Self {
            title: Text::new(Key::ServersRemoveTitle),
            lines: std::iter::once(body).chain(tab).collect(),
            confirm: Text::new(Key::ServersRemoveConfirm),
        }
    }

    /// Whether to log out of `server`, which forgets the sign-in.
    #[must_use]
    pub fn log_out(server: SharedString) -> Self {
        Self {
            title: Text::new(Key::LogOut),
            lines: vec![
                Text::new(Key::LogOutBody).arg("server", server),
                Text::new(Key::LogOutForgets),
            ],
            confirm: Text::new(Key::LogOut),
        }
    }
}

/// The dialog.
pub struct ConfirmDialog {
    id: &'static str,
    question: Question,
    kind: ButtonKind,
    cancel_focus: FocusHandle,
    cancel_label: Text,
    on_confirm: OnChoice,
    on_cancel: OnChoice,
}

impl ConfirmDialog {
    /// A dialog with element ids under `id` (`{id}-cancel`, `{id}-confirm`).
    pub fn new(
        id: &'static str,
        question: Question,
        kind: ButtonKind,
        on_confirm: OnChoice,
        on_cancel: OnChoice,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id,
            question,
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
    pub fn ask(
        host: &Entity<crate::OverlayHost>,
        id: &'static str,
        question: Question,
        kind: ButtonKind,
        on_confirm: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let dialog = cx.new(|cx| {
            let (own, host) = (cx.entity_id(), host.downgrade());
            // Its own overlay, and once: a second press may come after
            // `on_confirm` put another dialog on top.
            let close = Rc::new(move |window: &mut Window, cx: &mut App| {
                host.update(cx, |o, cx| o.close(own, window, cx))
                    .unwrap_or(false)
            });
            let cancelled: OnChoice = {
                let close = Rc::clone(&close);
                Rc::new(move |window, cx| {
                    close(window, cx);
                })
            };
            let confirmed: OnChoice = Rc::new(move |window, cx| {
                if close(window, cx) {
                    on_confirm(window, cx);
                }
            });
            Self::new(id, question, kind, confirmed, cancelled, cx)
        });
        crate::dialog::present(host, &dialog, window, cx);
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

    /// What a press of the confirm button does.
    #[cfg(any(test, feature = "test-support"))]
    pub fn confirm_handler(&self) -> OnChoice {
        Rc::clone(&self.on_confirm)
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
        frame(&t, self.question.title.clone())
            .children(self.question.lines.iter().enumerate().map(|(i, line)| {
                let name = format!("{}-line-{i}", self.id);
                div()
                    .debug_selector(move || name)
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
                                self.question.confirm.clone(),
                            )
                            .on_click(move |window, cx| on_confirm(window, cx)),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_removal_names_the_server_and_what_closes() {
        let body = Text::new(Key::ServersRemoveBody).arg("name", "Home");
        let closed = Question::new(
            Text::new(Key::ServersRemoveTitle),
            body,
            Key::ServersRemoveConfirm,
        );
        let mut open = closed.clone();
        open.lines.push(Text::new(Key::ServersRemoveOpen));
        assert_eq!(Question::remove_server("Home".into(), false), closed);
        assert_eq!(Question::remove_server("Home".into(), true), open);
    }

    #[test]
    fn a_log_out_names_the_server_and_what_goes() {
        let line = Text::new(Key::LogOutBody).arg("server", "Home");
        let question = Question {
            title: Text::new(Key::LogOut),
            lines: vec![line, Text::new(Key::LogOutForgets)],
            confirm: Text::new(Key::LogOut),
        };
        assert_eq!(Question::log_out("Home".into()), question);
    }
}
