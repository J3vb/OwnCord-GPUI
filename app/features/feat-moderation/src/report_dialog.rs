//! The window that reports a message, a file in it or a person to the
//! server's moderators. What was filled in stays when the server refuses it.

use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::moderation::{ModerationError, ReportReason};
use owncord_client::standing::{MAX_REPORT_CHARS, REPORT_REASONS, Reported};
use owncord_client::types::SessionId;
use owncord_ui::dialog::{buttons, close_later, error_line, frame, help, present};
use owncord_ui::moderation_words::{plain_line, reason_key};
use owncord_ui::{
    ComposerEditor, ComposerEvent, Key, OverlayHost, Text, Theme, Toast, ToastKind, UserText,
};

use crate::StandingActions;
use crate::actions::ask;
use crate::center::words::file_name;

/// One of the things a report can be about, and its name in the choice.
pub type Subject = (Reported, SharedString);

/// Which choice a row belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    Subject,
    Reason,
}

/// The window.
pub struct ReportDialog {
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    actions: Rc<dyn StandingActions>,
    session: SessionId,
    title: Text,
    subjects: Vec<Subject>,
    subject: usize,
    /// The place in [`REPORT_REASONS`].
    reason: Option<usize>,
    detail: ComposerEditor,
    /// The rows of both choices, subjects first.
    rows: Vec<FocusHandle>,
    busy: bool,
    error: Option<Text>,
    _typing: Subscription,
}

impl ReportDialog {
    /// Opens the window on `host` to report a message, with its files as
    /// `(id, name)`.
    pub fn message(
        host: &Entity<OverlayHost>,
        actions: Rc<dyn StandingActions>,
        session: SessionId,
        message: owncord_client::types::MessageId,
        files: Vec<(String, String)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let whole = Text::new(Key::ReportThisMessage).resolve();
        let mut subjects = vec![(Reported::Message(message), whole)];
        subjects.extend(files.into_iter().map(|(id, name)| {
            let name = Text::new(Key::ReportFile).arg("name", file_name(&name));
            (Reported::File(id), name.resolve())
        }));
        let title = Text::new(Key::ReportMessageTitle);
        Self::open(host, actions, session, title, subjects, window, cx);
    }

    /// Opens the window on `host` to report the member `user`.
    pub fn person(
        host: &Entity<OverlayHost>,
        actions: Rc<dyn StandingActions>,
        session: SessionId,
        (user, name): (owncord_client::types::UserId, &str),
        window: &mut Window,
        cx: &mut App,
    ) {
        let name = UserText::new(name.to_owned()).0;
        let title = Text::new(Key::ReportPersonTitle).arg("name", name.clone());
        let subjects = vec![(Reported::User(user), name)];
        Self::open(host, actions, session, title, subjects, window, cx);
    }

    fn open(
        host: &Entity<OverlayHost>,
        actions: Rc<dyn StandingActions>,
        session: SessionId,
        title: Text,
        subjects: Vec<Subject>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let detail = ComposerEditor::area(Text::new(Key::ReportDetail), 3, 8, window, cx);
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let _typing = detail.subscribe(window, cx, |this: &mut Self, ev, _, cx| {
                if matches!(ev, ComposerEvent::Changed) && this.error.take().is_some() {
                    cx.notify();
                }
            });
            let rows = (0..subjects.len() + REPORT_REASONS.len())
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect();
            Self {
                host: host.downgrade(),
                window: handle,
                actions,
                session,
                title,
                subjects,
                subject: 0,
                reason: None,
                detail,
                rows,
                busy: false,
                error: None,
                _typing,
            }
        });
        present(host, &dialog, window, cx);
        dialog.update(cx, |d, cx| {
            let first = if d.subjects.len() > 1 {
                0
            } else {
                d.subjects.len()
            };
            window.focus(&d.rows[first], cx);
        });
    }

    fn checked(&self, cx: &App) -> Result<(ReportReason, String), Text> {
        let reason = self
            .reason
            .and_then(|at| REPORT_REASONS.get(at).copied())
            .ok_or_else(|| Text::new(Key::ReportNoReason))?;
        let detail = plain_line(&self.detail.value(cx));
        if detail.chars().count() > MAX_REPORT_CHARS {
            return Err(Text::new(Key::ReportTooLong).arg("max", MAX_REPORT_CHARS.to_string()));
        }
        Ok((reason, detail))
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        cx.notify();
        let (reason, detail) = match self.checked(cx) {
            Ok(filled) => filled,
            Err(why) => {
                self.error = Some(why);
                return;
            }
        };
        let Some(api) = self.actions.standing(self.session, cx) else {
            self.error = Some(Text::new(Key::ReportFailed));
            return;
        };
        self.busy = true;
        self.error = None;
        let what = self.subjects[self.subject].0.clone();
        let answer = ask(
            &*self.actions,
            async move { api.report(what, reason, detail).await },
            cx,
        );
        cx.spawn(async move |this, cx| {
            let why = answer.await.err().map(refused);
            let told = this.update(cx, |this, cx| {
                this.busy = false;
                match why {
                    None => this.close(cx),
                    Some(key) => this.error = Some(Text::new(key)),
                }
                cx.notify();
            });
            // Closed before the answer came: how it ended is told anyway.
            let said = match why {
                None => Toast::new(ToastKind::Success, Text::new(Key::ReportSent)),
                Some(key) if told.is_err() => Toast::new(ToastKind::Error, Text::new(key)),
                Some(_) => return,
            };
            cx.update(|cx| said.show(cx));
        })
        .detach();
    }

    fn close(&self, cx: &mut Context<Self>) {
        close_later(&self.host, cx.entity_id(), self.window, cx);
    }

    fn pick(&mut self, of: Pick, at: usize, cx: &mut Context<Self>) {
        match of {
            Pick::Subject => self.subject = at,
            Pick::Reason => self.reason = Some(at),
        }
        self.error = None;
        cx.notify();
    }

    /// One row of a choice: a circle, filled when it is picked.
    fn row(
        &self,
        of: Pick,
        at: usize,
        label: SharedString,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (on, focus, id) = match of {
            Pick::Subject => (
                self.subject == at,
                &self.rows[at],
                format!("report-subject-{at}"),
            ),
            Pick::Reason => (
                self.reason == Some(at),
                &self.rows[self.subjects.len() + at],
                format!("report-reason-{at}"),
            ),
        };
        let selector = id.clone();
        div()
            .id(SharedString::from(id))
            .debug_selector(move || selector)
            .track_focus(focus)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .px(t.space.s2)
            .py(px(5.))
            .rounded(t.radius.sm)
            .border_1()
            .border_color(if focus.is_focused(window) {
                c.focus_ring
            } else {
                gpui::transparent_black()
            })
            .hover(move |s| s.bg(c.bg_hover))
            .cursor_pointer()
            .child(
                div()
                    .flex_none()
                    .size(px(16.))
                    .rounded_full()
                    .border_1()
                    .border_color(if on { c.accent } else { c.border_control })
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(on, |d| {
                        d.child(div().size(px(8.)).rounded_full().bg(c.accent))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(t.text.sm)
                    .text_color(c.text_normal)
                    .child(label),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.pick(of, at, cx)))
            .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                    this.pick(of, at, cx);
                    cx.stop_propagation();
                }
            }))
            .into_any_element()
    }

    fn choice(label: Key, rows: Vec<AnyElement>, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        div()
            .mb(t.space.s3)
            .child(
                div()
                    .mb(t.space.s1)
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(label).resolve()),
            )
            .children(rows)
            .into_any_element()
    }
}

/// What the window says when the server took no report.
fn refused(e: ModerationError) -> Key {
    use ModerationError as E;
    match e {
        E::Changed => Key::ReportTwice,
        E::RateLimited => Key::ReportLimit,
        E::Gone | E::Forbidden => Key::ReportGone,
        E::Invalid => Key::ReportInvalid,
        E::Unconfirmed => Key::ReportUnconfirmed,
        _ => Key::ReportFailed,
    }
}

impl Render for ReportDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let subjects = (self.subjects.len() > 1).then(|| {
            let rows = self.subjects.iter().enumerate();
            let rows = rows
                .map(|(i, (_, name))| self.row(Pick::Subject, i, name.clone(), window, cx))
                .collect();
            Self::choice(Key::ReportWhat, rows, cx)
        });
        let reasons = REPORT_REASONS.iter().enumerate();
        let reasons = reasons
            .map(|(i, r)| {
                let label = Text::new(reason_key(*r)).resolve();
                self.row(Pick::Reason, i, label, window, cx)
            })
            .collect();
        let (cancel, send) = (cx.weak_entity(), cx.weak_entity());
        frame(&t, self.title.clone())
            .debug_selector(|| "report".into())
            .child(help(&t, Text::new(Key::ReportPrivacy)))
            .children(subjects)
            .child(Self::choice(Key::ReportReasonLabel, reasons, cx))
            .child(
                div()
                    .debug_selector(|| "report-detail".into())
                    .child(self.detail.render_area("report-detail-field".into())),
            )
            .children(
                self.error
                    .clone()
                    .map(|e| error_line(&t, "report-error", e)),
            )
            .child(buttons(
                &t,
                "report",
                Text::new(Key::ReportSend),
                true,
                self.busy,
                move |_, cx| {
                    cancel.update(cx, |d, cx| d.close(cx)).ok();
                },
                move |_, cx| {
                    send.update(cx, |d, cx| d.submit(cx)).ok();
                },
            ))
    }
}
