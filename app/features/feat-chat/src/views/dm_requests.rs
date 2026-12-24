//! The Direct panel's "Requests" tab (design UI-12, D-136): the first
//! messages of people the viewer has not accepted, each with Accept, Ignore,
//! Delete… and Block…, a port of the current client's message requests inbox
//! (`features/message-requests/Inbox.ts`, `decisions.ts`).
//!
//! A request is a stranger's, so a row is text only: the sender's name with
//! an initial for an avatar (never the sender's picture), the held message as
//! plain text and when it was sent. Accept opens the new DM as a pick in the
//! Direct panel does. Delete and Block ask first.
//!
//! **Races.** One decision per row at a time (a busy row ignores a second
//! click). The list is core's: a request that a frame (another device) or an
//! answer removed leaves the tab, and with it the row's busy state, its error
//! and, when it is open, its confirm; the confirm also re-checks before it
//! sends. The answer of an accept shows the DM only while the viewer is still
//! on the session that asked (as the new message picker's, G-414).

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
    Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::DmError;
use owncord_client::types::{DmRequestId, InboxState, RequestRow, SessionId};
use owncord_ui::Avatar;
use owncord_ui::{Button, ButtonKind, ConfirmDialog, Key, Text, Theme};
use owncord_viewmodel::{ConnectionBadge, now_unix};

use super::direct::DirectDock;
use super::dm_data::ago_text;
use crate::Dismissal;

/// What a row's buttons ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Decision {
    Accept,
    Ignore,
    Delete,
    Block,
}

impl Decision {
    const ALL: [Self; 4] = [Self::Accept, Self::Ignore, Self::Delete, Self::Block];

    fn label(self, busy: Option<Self>) -> Key {
        match (self, busy == Some(self)) {
            (Self::Accept, false) => Key::RequestAccept,
            (Self::Accept, true) => Key::RequestAccepting,
            (Self::Ignore, false) => Key::RequestIgnore,
            (Self::Ignore, true) => Key::RequestIgnoring,
            (Self::Delete, false) => Key::RequestDelete,
            (Self::Delete, true) => Key::RequestDeleting,
            (Self::Block, false) => Key::RequestBlock,
            (Self::Block, true) => Key::RequestBlocking,
        }
    }

    fn done(self) -> Key {
        match self {
            Self::Accept => Key::RequestAccepted,
            Self::Ignore => Key::RequestIgnored,
            Self::Delete => Key::RequestDeleted,
            Self::Block => Key::RequestBlocked,
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Ignore => "ignore",
            Self::Delete => "delete",
            Self::Block => "block",
        }
    }

    /// Whether the button asks first (the current client's `confirmDecision`).
    fn asks(self) -> bool {
        matches!(self, Self::Delete | Self::Block)
    }
}

/// What one row remembers while the viewer decides.
#[derive(Debug, Default)]
struct RowUi {
    /// The decision awaiting its answer: the row's buttons are inert.
    busy: Option<Decision>,
    /// The words of the last refusal.
    error: Option<Text>,
}

/// The open Delete or Block confirm.
struct Confirm {
    session: SessionId,
    request: DmRequestId,
    dialog: WeakEntity<ConfirmDialog>,
}

/// The tab's state, for the session it was last read for.
#[derive(Default)]
pub(super) struct RequestsUi {
    session: Option<SessionId>,
    rows: HashMap<DmRequestId, RowUi>,
    confirm: Option<Confirm>,
    /// What the last decision did, until the next one or the panel closes.
    outcome: Option<Text>,
}

/// One request as the tab draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RequestLine {
    id: DmRequestId,
    name: SharedString,
    /// `@handle` when the nickname hides it.
    handle: Option<SharedString>,
    time: Option<SharedString>,
    /// `None`: the request holds no text.
    preview: Option<SharedString>,
    busy: Option<Decision>,
    error: Option<SharedString>,
}

/// One row of the tab, for tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestView {
    /// The sender's name.
    pub name: String,
    /// The held message, or the words for none.
    pub preview: String,
    /// A decision is awaiting its answer.
    pub busy: bool,
    /// The refusal line.
    pub error: Option<String>,
}

fn sender_name(r: &RequestRow) -> SharedString {
    if !r.sender.display_name.is_empty() {
        SharedString::from(r.sender.display_name.to_string())
    } else if !r.sender.username.is_empty() {
        SharedString::from(r.sender.username.to_string())
    } else {
        Text::new(Key::RequestUnknownSender).resolve()
    }
}

impl DirectDock {
    /// How many requests wait in the viewer's session: the tab's count.
    pub(super) fn waiting(&self, cx: &App) -> usize {
        let m = self.models.read(cx);
        m.navigator
            .read(cx)
            .session()
            .map_or(0, |s| m.requests.read(cx).count(s))
    }

    /// The request rows of `session`, newest first, with their UI state.
    pub(super) fn request_lines(&self, session: SessionId, now: i64, cx: &App) -> Vec<RequestLine> {
        let rows = self.models.read(cx).requests.read(cx).rows(session);
        let ui = (self.requests_ui.session == Some(session)).then_some(&self.requests_ui);
        rows.iter()
            .map(|r| {
                let state = ui.and_then(|u| u.rows.get(&r.id));
                let name = sender_name(r);
                let handle = (!r.sender.username.is_empty()
                    && r.sender.username.as_ref() != name.as_ref())
                .then(|| SharedString::from(format!("@{}", r.sender.username)));
                let at = if r.created_at.is_empty() {
                    r.preview.as_ref().map(|p| &p.at)
                } else {
                    Some(&r.created_at)
                };
                RequestLine {
                    id: r.id,
                    name,
                    handle,
                    time: at.and_then(|at| ago_text(at, now)),
                    preview: r.preview.as_ref().map(super::dm_data::held_line),
                    busy: state.and_then(|s| s.busy),
                    error: state.and_then(|s| s.error.as_ref()).map(Text::resolve),
                }
            })
            .collect()
    }

    /// What the Requests tab shows (tests).
    pub fn requests_view(&self, cx: &App) -> Vec<RequestView> {
        let Some(session) = self.models.read(cx).navigator.read(cx).session() else {
            return Vec::new();
        };
        self.request_lines(session, now_unix(), cx)
            .into_iter()
            .map(|l| RequestView {
                name: l.name.to_string(),
                preview: l.preview.map_or_else(
                    || Text::new(Key::RequestNoText).resolve().to_string(),
                    |p| p.to_string(),
                ),
                busy: l.busy.is_some(),
                error: l.error.map(|e| e.to_string()),
            })
            .collect()
    }

    /// The count the tab draws (tests).
    pub fn requests_count(&self, cx: &App) -> usize {
        self.waiting(cx)
    }

    /// Whether the Delete or Block confirm is open (tests).
    pub fn request_confirm_open(&self) -> bool {
        self.requests_ui
            .confirm
            .as_ref()
            .is_some_and(|c| c.dialog.upgrade().is_some())
    }

    /// The list or the viewer's server moved: rows of requests that left
    /// lose their state, and so does a confirm for one that left (or for
    /// another server), which then sends nothing.
    pub(super) fn requests_moved(&mut self, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let session = m.navigator.read(cx).session();
        let still = |s: SessionId, id: DmRequestId| {
            session == Some(s) && m.requests.read(cx).get(s, id).is_some()
        };
        let confirm_gone = self
            .requests_ui
            .confirm
            .as_ref()
            .is_some_and(|c| !still(c.session, c.request));
        if !m.navigator.read(cx).direct_open() {
            self.requests_ui.outcome = None;
        }
        let live: Vec<DmRequestId> = session
            .map(|s| m.requests.read(cx).rows(s).iter().map(|r| r.id).collect())
            .unwrap_or_default();
        if self.requests_ui.session != session {
            self.requests_ui.rows.clear();
            self.requests_ui.outcome = None;
            self.requests_ui.session = session;
        } else {
            self.requests_ui.rows.retain(|id, _| live.contains(id));
        }
        if confirm_gone {
            self.close_request_confirm(cx);
        }
        cx.notify();
    }

    fn close_request_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.requests_ui.confirm.take() else {
            return;
        };
        if confirm.dialog.upgrade().is_some()
            && let Some(shell) = self.shell.upgrade()
        {
            let overlay = shell.read(cx).overlay.clone();
            overlay.update(cx, |o, cx| o.clear(cx));
        }
    }

    /// A click on a row's button: Accept and Ignore go at once, Delete and
    /// Block ask first.
    fn press(
        &mut self,
        id: DmRequestId,
        how: Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.models.read(cx).navigator.read(cx).session() else {
            return;
        };
        let Some(row) = self
            .models
            .read(cx)
            .requests
            .read(cx)
            .get(session, id)
            .cloned()
        else {
            return;
        };
        if self.requests_ui.session == Some(session)
            && self
                .requests_ui
                .rows
                .get(&id)
                .is_some_and(|r| r.busy.is_some())
        {
            return;
        }
        if !how.asks() {
            self.decide(id, how, window.window_handle(), cx);
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let overlay = shell.read(cx).overlay.clone();
        if overlay.read(cx).depth() > 0 {
            return;
        }
        let name = sender_name(&row);
        let dock = cx.entity().downgrade();
        let handle = window.window_handle();
        let (title, body, confirm) = if how == Decision::Block {
            (
                Key::RequestBlockTitle,
                Key::RequestBlockBody,
                Key::RequestBlockConfirm,
            )
        } else {
            (
                Key::RequestDeleteTitle,
                Key::RequestDeleteBody,
                Key::RequestDeleteConfirm,
            )
        };
        let dialog = ConfirmDialog::ask(
            &overlay,
            "request-dialog",
            Text::new(title).arg("name", name.clone()),
            vec![Text::new(body).arg("name", name)],
            Text::new(confirm),
            ButtonKind::Danger,
            move |_, cx| {
                drop(dock.update(cx, |d, cx| {
                    d.requests_ui.confirm = None;
                    // The request may have left while the dialog was up:
                    // nothing is sent for one that did.
                    let here = d.models.read(cx).navigator.read(cx).session() == Some(session)
                        && d.models
                            .read(cx)
                            .requests
                            .read(cx)
                            .get(session, id)
                            .is_some();
                    if here {
                        d.decide(id, how, handle, cx);
                    }
                }));
            },
            window,
            cx,
        );
        self.requests_ui.confirm = Some(Confirm {
            session,
            request: id,
            dialog: dialog.downgrade(),
        });
    }

    /// Sends `how` for request `id`; its answer lands in [`Self::answered`].
    fn decide(
        &mut self,
        id: DmRequestId,
        how: Decision,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.models.read(cx).navigator.read(cx).session() else {
            return;
        };
        let Some(row) = self
            .models
            .read(cx)
            .requests
            .read(cx)
            .get(session, id)
            .cloned()
        else {
            return;
        };
        if self.requests_ui.session != Some(session) {
            self.requests_ui.rows.clear();
            self.requests_ui.session = Some(session);
        }
        let ui = self.requests_ui.rows.entry(id).or_default();
        // One decision per row: a second click while one is out sends nothing.
        if ui.busy.is_some() {
            return;
        }
        ui.busy = Some(how);
        ui.error = None;
        self.requests_ui.outcome = None;
        cx.notify();
        let name = sender_name(&row);
        let asked_at = self.models.read(cx).navigator.read(cx).on_screen();
        let dock = cx.entity().downgrade();
        match how {
            Decision::Accept => self.chat.accept_request(
                session,
                id,
                Box::new(move |result, cx| {
                    let channel = result.as_ref().ok().copied();
                    drop(dock.update(cx, |d, cx| {
                        d.answered(session, id, how, result.err(), &name, cx)
                    }));
                    if let Some(channel) = channel {
                        // The DM opens in a later step (the answer may come
                        // from inside a window update, G-413), and only while
                        // the viewer is on the server that asked (G-414) and
                        // opened nothing else.
                        cx.defer(move |cx| {
                            drop(window.update(cx, |_, window, cx| {
                                let narrow = DirectDock::narrow(window);
                                drop(dock.update(cx, |d, cx| {
                                    d.show_asked(session, channel, asked_at, narrow, cx);
                                }));
                            }));
                        });
                    }
                }),
                cx,
            ),
            Decision::Ignore | Decision::Delete | Decision::Block => {
                let dismissal = match how {
                    Decision::Ignore => Dismissal::Ignore,
                    Decision::Delete => Dismissal::Delete,
                    _ => Dismissal::Block,
                };
                self.chat.dismiss_request(
                    session,
                    id,
                    dismissal,
                    Box::new(move |result, cx| {
                        drop(dock.update(cx, |d, cx| {
                            d.answered(session, id, how, result.err(), &name, cx)
                        }));
                    }),
                    cx,
                );
            }
        }
    }

    /// A decision's answer. A refusal frees the row and shows its words; a
    /// yes keeps the row busy until the list drops it (core removes the
    /// request in the same group of deltas, so that is at once). The outcome
    /// line says it for a row that is gone. An answer for another server
    /// changes nothing.
    fn answered(
        &mut self,
        session: SessionId,
        id: DmRequestId,
        how: Decision,
        refused: Option<DmError>,
        name: &SharedString,
        cx: &mut Context<Self>,
    ) {
        if self.requests_ui.session != Some(session) {
            return;
        }
        let row = self.requests_ui.rows.get_mut(&id);
        match refused {
            None => {
                self.requests_ui.outcome = Some(Text::new(how.done()).arg("name", name.clone()));
            }
            Some(e) => {
                // A request handled elsewhere leaves the list on the next
                // read, and an accepted one is gone already although its
                // conversation could not be read: the words for those stand
                // above the list.
                let key = match e {
                    DmError::Stale => Key::RequestStale,
                    DmError::NotOpenYet => Key::RequestAcceptedNotOpen,
                    _ => Key::RequestFailed,
                };
                let words = Text::new(key).arg("name", name.clone());
                let above = key != Key::RequestFailed;
                if above {
                    self.requests_ui.outcome = Some(words.clone());
                }
                if let Some(row) = row {
                    row.busy = None;
                    row.error = (!above).then_some(words);
                }
            }
        }
        cx.notify();
    }

    /// Why the list may be missing or old, `None` when it is neither.
    fn requests_status(&self, session: SessionId, cx: &App) -> Option<Key> {
        let m = self.models.read(cx);
        let connected = m
            .servers
            .read(cx)
            .entry(session)
            .is_some_and(|e| e.badge == ConnectionBadge::Connected);
        if !connected {
            return Some(Key::RequestsReconnecting);
        }
        match m.requests.read(cx).inbox(session) {
            InboxState::Reading => Some(Key::RequestsLoading),
            InboxState::Failed => Some(Key::RequestsUnavailable),
            InboxState::Ready => None,
        }
    }

    /// The tab's status and outcome lines (tests).
    pub fn requests_lines(&self, cx: &App) -> (Option<String>, Option<String>) {
        let session = self.models.read(cx).navigator.read(cx).session();
        let status = session.and_then(|s| self.requests_status(s, cx));
        let words = |t: Text| t.resolve().to_string();
        (
            status.map(|k| words(Text::new(k))),
            self.requests_ui.outcome.clone().map(words),
        )
    }

    fn requests_retry(&self, session: SessionId) -> AnyElement {
        let chat = Rc::clone(&self.chat);
        div()
            .debug_selector(|| "requests-retry".into())
            .self_start()
            .child(
                Button::new(
                    "requests-retry",
                    ButtonKind::Secondary,
                    Text::new(Key::RequestsRetry),
                )
                .small()
                .on_click(move |_, cx| chat.read_requests(session, cx)),
            )
            .into_any_element()
    }

    /// The Requests tab: its intro, the rows or the empty line.
    pub(super) fn requests_body(
        &self,
        lines: &[RequestLine],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let session = self.models.read(cx).navigator.read(cx).session();
        let status = session.and_then(|s| self.requests_status(s, cx));
        let retry = session
            .filter(|_| status == Some(Key::RequestsUnavailable))
            .map(|s| self.requests_retry(s));
        let rows: Vec<AnyElement> = lines
            .iter()
            .enumerate()
            .map(|(i, line)| self.request_row(i, line, cx))
            .collect();
        div()
            .debug_selector(|| "dm-requests".into())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(t.space.s3)
                    .py(t.space.s2)
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .flex()
                    .flex_col()
                    .gap(t.space.s1)
                    .child(Text::new(Key::RequestsIntro).resolve())
                    .child(Text::new(Key::RequestsHelp).resolve())
                    .when_some(status, |d, k| {
                        d.child(
                            div()
                                .debug_selector(|| "requests-status".into())
                                .text_color(c.text_normal)
                                .child(Text::new(k).resolve()),
                        )
                    })
                    .children(retry)
                    .when_some(self.requests_ui.outcome.as_ref(), |d, words| {
                        d.child(
                            div()
                                .debug_selector(|| "requests-outcome".into())
                                .text_color(c.text_normal)
                                .child(words.resolve()),
                        )
                    }),
            )
            .map(|d| {
                if rows.is_empty() && status.is_some() {
                    // The list is not known to be empty.
                    d
                } else if rows.is_empty() {
                    d.child(
                        div()
                            .debug_selector(|| "requests-empty".into())
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(t.text.md)
                            .text_color(c.text_muted)
                            .child(Text::new(Key::RequestsEmpty).resolve()),
                    )
                } else {
                    d.child(
                        div()
                            .id("dm-requests-list")
                            .flex_1()
                            .min_h_0()
                            .px(t.space.s2)
                            .pb(t.space.s2)
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(t.space.s2)
                            .children(rows),
                    )
                }
            })
            .into_any_element()
    }

    fn request_row(&self, i: usize, line: &RequestLine, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = line.id;
        let buttons = Decision::ALL.map(|how| {
            let dock = cx.entity().downgrade();
            let sel = format!("request-{}-{i}", how.slug());
            div().debug_selector(move || sel.clone()).flex_none().child(
                Button::new(
                    (how.slug(), i),
                    if how == Decision::Accept {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Secondary
                    },
                    Text::new(how.label(line.busy)),
                )
                .small()
                .on_click(move |window, cx| {
                    drop(dock.update(cx, |d, cx| d.press(id, how, window, cx)));
                }),
            )
        });
        div()
            .debug_selector(move || format!("request-row-{i}"))
            .flex_none()
            .p(t.space.s2)
            .flex()
            .flex_col()
            .gap(t.space.s1)
            .rounded(t.radius.sm)
            .bg(c.bg_primary)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .child(Avatar::new(line.name.clone(), px(28.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_baseline()
                            .gap(t.space.s2)
                            .child(
                                div()
                                    .truncate()
                                    .text_size(t.text.md)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c.header_primary)
                                    .child(line.name.clone()),
                            )
                            .when_some(line.handle.clone(), |d, h| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(t.text.xs)
                                        .text_color(c.text_muted)
                                        .child(h),
                                )
                            }),
                    )
                    .when_some(line.time.clone(), |d, time| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(t.text.xs)
                                .text_color(c.text_muted)
                                .child(time),
                        )
                    }),
            )
            .child(
                div()
                    .debug_selector(move || format!("request-preview-{i}"))
                    .text_size(t.text.sm)
                    .text_color(if line.preview.is_some() {
                        c.text_normal
                    } else {
                        c.text_muted
                    })
                    .line_clamp(3)
                    .child(
                        line.preview
                            .clone()
                            .unwrap_or_else(|| Text::new(Key::RequestNoText).resolve()),
                    ),
            )
            .child(div().flex().flex_wrap().gap(t.space.s1).children(buttons))
            .when_some(line.error.clone(), |d, e| {
                d.child(
                    div()
                        .debug_selector(move || format!("request-error-{i}"))
                        .text_size(t.text.xs)
                        .text_color(c.text_danger)
                        .child(e),
                )
            })
            .into_any_element()
    }
}
