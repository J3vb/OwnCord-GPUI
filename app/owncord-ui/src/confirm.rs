//! A yes/no confirm dialog for the [`OverlayHost`](crate::OverlayHost): a
//! title, one or more lines of text, Cancel and a confirm button. Cancel
//! takes the focus when the dialog opens, so Enter never confirms by
//! accident (UI-03 look; UI-17 Log out).

use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    StyledText, Window, div, prelude::FluentBuilder as _, px, relative,
};

use crate::dialog::{How, card, closable_title, frame, row};
use crate::kit::ButtonKind;
use crate::text::{Key, Text};
use crate::theme::{Theme, ThemeTokens};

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
    /// What it is about, quoted under them.
    pub quote: Option<Quote>,
    /// A quieter last line.
    pub tip: Option<Text>,
    /// The words of a line written bold, such as the name of what goes.
    pub strong: Option<SharedString>,
    /// Whether a close button stands at the heading.
    pub closable: bool,
    /// The button that does it.
    pub confirm: Text,
}

/// Something somebody wrote, shown in a question about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    /// Who wrote it.
    pub author: SharedString,
    /// What it says.
    pub text: SharedString,
}

impl Question {
    /// A question with one line.
    #[must_use]
    pub fn new(title: Text, line: Text, confirm: Key) -> Self {
        Self::lines(title, vec![line], confirm)
    }

    /// A question with `lines` and nothing quoted.
    #[must_use]
    pub fn lines(title: Text, lines: Vec<Text>, confirm: Key) -> Self {
        Self {
            title,
            lines,
            quote: None,
            tip: None,
            strong: None,
            closable: false,
            confirm: Text::new(confirm),
        }
    }

    /// The question about `what`, written bold, with a close button.
    #[must_use]
    pub fn about(mut self, what: SharedString) -> Self {
        self.strong = Some(what);
        self.closable = true;
        self
    }

    /// Whether to take the saved server `name` out of the app; `open` when
    /// it is signed in to.
    #[must_use]
    pub fn remove_server(name: SharedString, open: bool) -> Self {
        let body = Text::new(Key::ServersRemoveBody).arg("name", name);
        let tab = open.then(|| Text::new(Key::ServersRemoveOpen));
        Self::lines(
            Text::new(Key::ServersRemoveTitle),
            std::iter::once(body).chain(tab).collect(),
            Key::ServersRemoveConfirm,
        )
    }

    /// Whether to log out of `server`, which forgets the sign-in.
    #[must_use]
    pub fn log_out(server: SharedString) -> Self {
        let lines = vec![
            Text::new(Key::LogOutBody).arg("server", server),
            Text::new(Key::LogOutForgets),
        ];
        Self::lines(Text::new(Key::LogOut), lines, Key::LogOut)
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
        let labels = (
            self.cancel_label.clone(),
            self.kind,
            self.question.confirm.clone(),
        );
        let how = How {
            cancel_focus: Some(&self.cancel_focus),
            ..How::default()
        };
        let line = |name: String, text: &Text| {
            div()
                .debug_selector(move || name)
                .mb(t.space.s2)
                .text_color(t.colors.text_muted)
                .child(bolded(text.resolve(), self.question.strong.as_ref()))
        };
        let lines = self.question.lines.iter().enumerate();
        let lines = lines.map(|(i, text)| {
            line(format!("{}-line-{i}", self.id), text)
                .text_size(t.text.md)
                .line_height(relative(1.6))
        });
        let tip = self.question.tip.as_ref().map(|text| {
            line(format!("{}-tip", self.id), text)
                .mt(t.space.s2)
                .text_size(t.text.sm)
        });
        let heading = self.question.title.clone();
        let head = if self.question.closable {
            let close = Rc::clone(&on_cancel);
            let id = format!("{}-close", self.id);
            card(&t).child(closable_title(&t, heading, id, move |window, cx| {
                close(window, cx);
            }))
        } else {
            frame(&t, heading)
        };
        head.children(lines)
            .children(self.question.quote.as_ref().map(|q| quoted(&t, self.id, q)))
            .children(tip)
            .child(row(
                &t,
                self.id,
                labels,
                (true, false),
                how,
                move |window, cx| on_cancel(window, cx),
                move |window, cx| on_confirm(window, cx),
            ))
    }
}

/// `line` with `strong`, where it stands in it, in bold.
fn bolded(line: SharedString, strong: Option<&SharedString>) -> StyledText {
    let at = strong.and_then(|s| line.find(s.as_ref()).map(|at| at..at + s.len()));
    let bold = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..HighlightStyle::default()
    };
    StyledText::new(line).with_highlights(at.map(|r| (r, bold)))
}

/// The quote, with a bar at its left (`.msg-delete-preview`).
fn quoted(t: &ThemeTokens, id: &'static str, quote: &Quote) -> Div {
    div()
        .debug_selector(move || format!("{id}-quote"))
        .my(t.space.s2)
        .px(t.space.s3)
        .py(t.space.s2)
        .flex()
        .flex_col()
        .gap(px(2.))
        .border_l(px(3.))
        .border_color(t.colors.border)
        .rounded(t.radius.sm)
        .bg(t.colors.bg_secondary)
        .text_size(t.text.md)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.header_primary)
                .child(quote.author.clone()),
        )
        .when(!quote.text.is_empty(), |d| {
            d.child(
                div()
                    .text_color(t.colors.text_normal)
                    .child(quote.text.clone()),
            )
        })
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
        let lines = vec![line, Text::new(Key::LogOutForgets)];
        let question = Question::lines(Text::new(Key::LogOut), lines, Key::LogOut);
        assert_eq!(Question::log_out("Home".into()), question);
    }
}
