//! Account standing, the moderation history with the user's appeals, and My
//! reports (UI-117), on the Privacy & safety page.
//!
//! The server keeps all of it: the page reads it when it shows and again
//! when something may have changed, and drops it when the window closes.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::moderation::{ActionKind, ModerationError, QueueState, ReportOutcome};
use owncord_client::standing::{MyAppeal, MyReport, OwnAction, StandingApi};
use owncord_client::types::SessionId;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::moderation_words::{kind_key, report_title};
use owncord_ui::{
    Button, ButtonKind, ConfirmDialog, Key, OverlayHost, Text, Theme, UserText, time_text,
};
use owncord_viewmodel::{
    ViewModels, local_time, now_unix, now_unix_ms, parse_server_time, server_time_label, today,
};

use crate::SettingsActions;
use crate::appeal_dialog::AppealDialog;
use crate::pages::section;

/// One list of the page: what came last stays on screen while it is read
/// again.
struct Part<T> {
    rows: Option<Vec<T>>,
    failed: bool,
    /// Counts the reads: only the last one's answer counts.
    asked: u64,
}

impl<T> Default for Part<T> {
    fn default() -> Self {
        Self {
            rows: None,
            failed: false,
            asked: 0,
        }
    }
}

impl<T> Part<T> {
    fn land(&mut self, asked: u64, answer: Result<Vec<T>, ModerationError>) {
        if self.asked != asked {
            return;
        }
        self.failed = answer.is_err();
        if let Ok(rows) = answer {
            self.rows = Some(rows);
        }
    }

    fn forget(&mut self) {
        self.rows = None;
        self.failed = false;
        self.asked += 1;
    }
}

/// The sections' state, for one session at a time.
pub struct Standing {
    models: Entity<ViewModels>,
    actions: Rc<dyn SettingsActions>,
    overlay: Entity<OverlayHost>,
    session: Option<SessionId>,
    api: Option<Arc<dyn StandingApi>>,
    /// The change counter at the last read.
    seen: u64,
    history: Part<OwnAction>,
    appeals: Part<MyAppeal>,
    reports: Part<MyReport>,
    /// The appeal being taken back, and what went wrong with the last one.
    withdrawing: Option<String>,
    refused: Option<(String, Key)>,
    /// Draws again when the timeout on screen ends.
    expiry: Option<Task<()>>,
    _changes: Subscription,
}

impl Standing {
    /// The sections over `models`; they ask on `overlay`.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn SettingsActions>,
        overlay: Entity<OverlayHost>,
        cx: &mut Context<Self>,
    ) -> Self {
        let signals = models.read(cx).moderation_signals.clone();
        let _changes = cx.observe(&signals, |this, _, cx| this.changed(cx));
        Self {
            models,
            actions,
            overlay,
            session: None,
            api: None,
            seen: 0,
            history: Part::default(),
            appeals: Part::default(),
            reports: Part::default(),
            withdrawing: None,
            refused: None,
            expiry: None,
            _changes,
        }
    }

    /// The sections show for `session` now, or not at all: then nothing of
    /// them is kept.
    pub fn show(&mut self, session: Option<SessionId>, cx: &mut Context<Self>) {
        if self.session == session {
            return;
        }
        self.session = session;
        self.api = session.and_then(|s| self.actions.standing(s, cx));
        self.history.forget();
        self.appeals.forget();
        self.reports.forget();
        self.withdrawing = None;
        self.refused = None;
        self.expiry = None;
        self.seen = self.counter(cx);
        self.read_own(cx);
        self.read_reports(cx);
    }

    fn counter(&self, cx: &App) -> u64 {
        let signals = self.models.read(cx).moderation_signals.read(cx);
        self.session.map_or(0, |s| signals.changes(s).own)
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        let now = self.counter(cx);
        if self.session.is_some() && now != self.seen {
            self.seen = now;
            self.read_own(cx);
        }
    }

    /// Reads one list into the part `of` names.
    fn read<T: Send + 'static>(
        &mut self,
        of: fn(&mut Self) -> &mut Part<T>,
        ask: impl Future<Output = Result<Vec<T>, ModerationError>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let part = of(self);
        part.asked += 1;
        part.failed = false;
        let asked = part.asked;
        let answer = crate::ask_or(&*self.actions, ModerationError::Failed, ask, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                of(this).land(asked, answer);
                this.wait_for_the_end(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn read_own(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let other = Arc::clone(&api);
        self.read(|s| &mut s.history, async move { api.history().await }, cx);
        self.read(
            |s| &mut s.appeals,
            async move { other.my_appeals().await },
            cx,
        );
    }

    fn read_reports(&mut self, cx: &mut Context<Self>) {
        if let Some(api) = self.api.clone() {
            self.read(
                |s| &mut s.reports,
                async move { api.my_reports().await },
                cx,
            );
        }
    }

    fn timed_out_until(&self, cx: &App) -> Option<i64> {
        self.models
            .read(cx)
            .timed_out_until(self.session?, now_unix_ms(), cx)
    }

    /// The page would go on showing a timeout that is over.
    fn wait_for_the_end(&mut self, cx: &mut Context<Self>) {
        self.expiry = self.timed_out_until(cx).map(|until| {
            let left = u64::try_from(until - now_unix_ms()).unwrap_or(0);
            // The longest timeout is 28 days; a little more than is left, so
            // that it is over when the page draws.
            let wait = cx
                .background_executor()
                .timer(Duration::from_millis(left + 500));
            cx.spawn(async move |this, cx| {
                wait.await;
                this.update(cx, |_, cx| cx.notify()).ok();
            })
        });
    }

    fn time(&self, at: &str, cx: &App) -> SharedString {
        let m = self.models.read(cx);
        server_time_label(at, m.times.read(cx), m.tz())
            .map(time_text)
            .unwrap_or_default()
    }

    fn with_time(&self, key: Key, at: &str, cx: &App) -> SharedString {
        Text::new(key).arg("time", self.time(at, cx)).resolve()
    }

    /// The sections, top to bottom; none on a server that has none.
    pub(crate) fn sections(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.api.is_none() {
            return Vec::new();
        }
        vec![
            section(Key::StandHeading, [self.standing_line(cx)], cx),
            self.history_section(cx),
            self.reports_section(cx),
        ]
    }

    fn standing_line(&self, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let until = self.timed_out_until(cx).and_then(|ms| {
            let m = self.models.read(cx);
            let local = local_time(ms / 1000, m.tz())?;
            Some(time_text(m.times.read(cx).time_label(local, today(m.tz()))))
        });
        let (face, color, text) = match until {
            Some(time) => (
                IconName::TriangleAlert,
                t.colors.text_warning,
                Text::new(Key::StandTimedOut).arg("time", time),
            ),
            None => (
                IconName::Check,
                t.colors.text_positive,
                Text::new(Key::StandGood),
            ),
        };
        div()
            .debug_selector(move || {
                let state = if face == IconName::Check {
                    "good"
                } else {
                    "timed-out"
                };
                format!("standing-{state}")
            })
            .py(px(8.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .child(icon(face).size(px(16.)).text_color(color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_normal)
                    .child(text.resolve()),
            )
            .into_any_element()
    }

    fn history_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        if self.history.failed {
            rows.push(failed_row(
                "standing-history-retry",
                Key::StandHistoryFailed,
                Self::read_own,
                cx,
            ));
        } else if self.appeals.failed {
            rows.push(failed_row(
                "standing-appeals-retry",
                Key::StandAppealsFailed,
                Self::read_own,
                cx,
            ));
        }
        match &self.history.rows {
            None if self.history.failed => {}
            None => rows.push(quiet(Key::StandLoading, cx)),
            Some(all) => {
                rows.extend(all.iter().map(|a| self.action(a, cx)));
                rows.extend(self.orphans(all, cx));
                rows.push(quiet(
                    if rows.is_empty() {
                        Key::StandHistoryNone
                    } else {
                        Key::StandHistoryHint
                    },
                    cx,
                ));
            }
        }
        section(Key::StandHistory, rows, cx)
    }

    /// The appeals whose action is erased: they stand on their own.
    fn orphans(&self, history: &[OwnAction], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let of_a_row = |id: &str| {
            let mut refs = history.iter().filter_map(|a| a.appeal.as_ref());
            refs.any(|a| a.id == id)
        };
        let all = self.appeals.rows.iter().flatten();
        all.filter(|a| a.action_kind == ActionKind::Unknown && !of_a_row(&a.id))
            .map(|a| {
                div()
                    .py(px(8.))
                    .child(line(Text::new(Key::StandAppealErased).resolve(), false, cx))
                    .child(self.appeal(&a.id, a.state, a.action_kind, cx))
                    .into_any_element()
            })
            .collect()
    }

    fn action(&self, a: &OwnAction, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let reason = if a.reason.is_empty() {
            Text::new(Key::StandNoReason)
        } else {
            Text::new(Key::StandReason).arg("reason", UserText::new(a.reason.clone()).0)
        };
        let reason = reason.resolve();
        let kind = Text::new(kind_key(a.kind)).resolve();
        let id = a.id;
        let button = a.appealable.then(|| {
            let title = Text::new(Key::StandAppealTitle)
                .arg("kind", kind.clone())
                .arg("time", self.time(&a.created_at.0, cx));
            let (me, about) = (cx.weak_entity(), reason.clone());
            small_button(
                format!("standing-appeal-{id}"),
                Key::StandAppeal,
                false,
                move |window, cx| {
                    let (title, about) = (title.clone(), about.clone());
                    me.update(cx, |this, cx| this.ask_appeal(id, title, about, window, cx))
                        .ok();
                },
            )
        });
        div()
            .debug_selector(move || format!("standing-action-{id}"))
            .py(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s3)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(headline(kind, self.time(&a.created_at.0, cx), cx))
                            .child(line(reason, true, cx))
                            .children(self.status(a, cx).map(|s| line(s, false, cx))),
                    )
                    .children(button),
            )
            .children(
                a.appeal
                    .as_ref()
                    .map(|r| self.appeal(&r.id, r.state, a.kind, cx)),
            )
            .into_any_element()
    }

    /// Where an action stands.
    fn status(&self, a: &OwnAction, cx: &App) -> Option<SharedString> {
        if a.kind == ActionKind::Warning {
            let key = if a.acknowledged_at.is_some() {
                Key::StandAcknowledged
            } else {
                Key::StandNotAcknowledged
            };
            return Some(Text::new(key).resolve());
        }
        if let Some(at) = &a.lifted_at {
            return Some(self.with_time(Key::StandLifted, &at.0, cx));
        }
        let at = a.expires_at.as_ref()?;
        let runs = parse_server_time(&at.0).is_some_and(|end| end > now_unix());
        let key = if runs {
            Key::StandActiveUntil
        } else {
            Key::StandEnded
        };
        Some(self.with_time(key, &at.0, cx))
    }

    /// The appeal `id` under what it is about. Its own row has the dates
    /// and the answer; without it the state still shows.
    fn appeal(
        &self,
        id: &str,
        state: QueueState,
        kind: ActionKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let own = self.appeals.rows.iter().flatten().find(|a| a.id == id);
        let state = own.map_or(state, |a| a.state);
        let runs = matches!(state, QueueState::Open | QueueState::Assigned);
        let title = match state {
            QueueState::Open => Key::StandAppealOpen,
            QueueState::Assigned => Key::StandAppealAssigned,
            QueueState::Upheld => Key::StandAppealUpheld,
            QueueState::Overturned => Key::StandAppealOverturned,
            QueueState::Withdrawn => Key::StandAppealWithdrawn,
            _ => Key::StandAppealUnknown,
        };
        let mut lines = Vec::new();
        if let Some(own) = own {
            let filed = if runs {
                Key::StandAppealFiled
            } else {
                Key::StandAppealFiledShort
            };
            lines.push(self.with_time(filed, &own.created_at.0, cx));
            if let Some(at) = &own.decided_at {
                lines.push(self.with_time(Key::StandAppealDecided, &at.0, cx));
            }
            if let Some(note) = own.decision_note.as_ref().filter(|n| !n.is_empty()) {
                let note = UserText::new(note.clone()).0;
                lines.push(Text::new(Key::StandAppealNote).arg("note", note).resolve());
            }
        }
        if state == QueueState::Overturned && kind == ActionKind::Removal {
            lines.push(Text::new(Key::StandAppealRemoval).resolve());
        }
        let refused = self.refused.as_ref().filter(|(of, _)| of == id);
        let (me, appeal) = (cx.weak_entity(), id.to_owned());
        let busy = self.withdrawing.is_some();
        div()
            .mt(px(6.))
            .px(px(10.))
            .py(px(8.))
            .border_l_2()
            .border_color(if runs { c.text_link } else { c.border_control })
            .bg(c.bg_tertiary)
            .flex()
            .items_center()
            .gap(t.space.s3)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(Text::new(title).resolve()),
                    )
                    .children(lines.into_iter().map(|l| line(l, false, cx)))
                    .children(refused.map(|(_, key)| {
                        div()
                            .debug_selector(|| "standing-withdraw-error".into())
                            .text_size(t.text.xs)
                            .text_color(c.text_danger)
                            .child(Text::new(*key).resolve())
                    })),
            )
            .when(runs, |d| {
                d.child(small_button(
                    format!("standing-withdraw-{id}"),
                    Key::StandWithdraw,
                    busy,
                    move |window, cx| {
                        let id = appeal.clone();
                        me.update(cx, |this, cx| this.ask_withdraw(id, window, cx))
                            .ok();
                    },
                ))
            })
            .into_any_element()
    }

    fn ask_appeal(
        &mut self,
        id: i64,
        title: Text,
        reason: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let (me, session, actions) = (cx.weak_entity(), self.session, Rc::clone(&self.actions));
        let send = Box::new(move |text: String, cx: &mut App| {
            let api = Arc::clone(&api);
            let call = async move { api.appeal(id, text).await };
            let answer = crate::ask_or(&*actions, ModerationError::Failed, call, cx);
            let me = me.clone();
            cx.spawn(async move |cx| {
                let answer = answer.await;
                // Sent or refused, the history says what is true now.
                me.update(cx, |this, cx| {
                    if this.session == session && answer != Err(ModerationError::Invalid) {
                        this.read_own(cx);
                    }
                })
                .ok();
                answer
            })
        });
        AppealDialog::open(
            &self.overlay,
            (session, id),
            title,
            reason,
            send,
            window,
            cx,
        );
    }

    fn ask_withdraw(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let (me, session) = (cx.weak_entity(), self.session);
        ConfirmDialog::ask(
            &self.overlay,
            "standing-withdraw",
            Text::new(Key::StandWithdrawTitle),
            vec![Text::new(Key::StandWithdrawBody)],
            Text::new(Key::StandWithdrawSend),
            ButtonKind::Primary,
            move |_, cx| {
                me.update(cx, |this, cx| {
                    if this.session == session {
                        this.withdraw(id.clone(), cx);
                    }
                })
                .ok();
            },
            window,
            cx,
        );
    }

    fn withdraw(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| self.withdrawing.is_none()) else {
            return;
        };
        self.withdrawing = Some(id.clone());
        self.refused = None;
        let (session, appeal) = (self.session, id.clone());
        let call = async move { api.withdraw(appeal).await };
        let answer = crate::ask_or(&*self.actions, ModerationError::Failed, call, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if this.session != session {
                    return;
                }
                this.withdrawing = None;
                this.refused = match answer {
                    Ok(()) => None,
                    Err(ModerationError::Changed | ModerationError::Gone) => {
                        Some((id, Key::StandWithdrawClosed))
                    }
                    Err(_) => Some((id, Key::StandWithdrawFailed)),
                };
                this.read_own(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn reports_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        if self.reports.failed {
            rows.push(failed_row(
                "standing-reports-retry",
                Key::StandReportsFailed,
                Self::read_reports,
                cx,
            ));
        }
        match &self.reports.rows {
            None if self.reports.failed => {}
            None => rows.push(quiet(Key::StandLoading, cx)),
            Some(all) => {
                rows.extend(all.iter().map(|r| {
                    let id = r.id.clone();
                    let title = report_title(r.target_type, r.reason);
                    div()
                        .debug_selector(move || format!("standing-report-{id}"))
                        .py(px(8.))
                        .child(headline(title, self.time(&r.created_at.0, cx), cx))
                        .child(line(Text::new(report_state(r)).resolve(), false, cx))
                        .into_any_element()
                }));
                rows.push(quiet(
                    if rows.is_empty() {
                        Key::StandReportsNone
                    } else {
                        Key::StandReportsHint
                    },
                    cx,
                ));
            }
        }
        section(Key::StandReports, rows, cx)
    }
}

/// Where a report of the user stands.
fn report_state(r: &MyReport) -> Key {
    match (r.state, r.outcome) {
        (QueueState::Open, _) => Key::StandReportOpen,
        (QueueState::Assigned, _) => Key::StandReportAssigned,
        (_, ReportOutcome::Actioned) => Key::StandReportActioned,
        (_, ReportOutcome::NoAction) => Key::StandReportNoAction,
        (_, ReportOutcome::Duplicate) => Key::StandReportDuplicate,
        (_, ReportOutcome::SubjectErased) => Key::StandReportErased,
        (_, ReportOutcome::Unknown) => Key::StandReportClosed,
    }
}

/// "Timeout Today at 9:55".
fn headline(title: SharedString, time: SharedString, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .flex()
        .flex_wrap()
        .items_baseline()
        .gap_x(px(6.))
        .child(
            div()
                .text_size(t.text.sm)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_normal)
                .child(title),
        )
        .child(
            div()
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(time),
        )
        .into_any_element()
}

/// A line under a headline; `main` is what somebody wrote.
fn line(text: SharedString, main: bool, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .text_size(if main { t.text.sm } else { t.text.xs })
        .text_color(if main {
            t.colors.text_normal
        } else {
            t.colors.text_muted
        })
        .child(text)
        .into_any_element()
}

fn quiet(key: Key, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .py(px(8.))
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(Text::new(key).resolve())
        .into_any_element()
}

fn small_button(
    id: String,
    label: Key,
    busy: bool,
    run: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let sel = id.clone();
    div()
        .debug_selector(move || sel.clone())
        .flex_none()
        .child(
            Button::new(
                SharedString::from(id),
                ButtonKind::Secondary,
                Text::new(label),
            )
            .small()
            .disabled(busy)
            .on_click(run),
        )
        .into_any_element()
}

/// A list did not come, with a way to ask again.
fn failed_row(
    id: &'static str,
    key: Key,
    again: fn(&mut Standing, &mut Context<Standing>),
    cx: &mut Context<Standing>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let me = cx.weak_entity();
    div()
        .py(px(8.))
        .flex()
        .items_center()
        .gap(t.space.s3)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(t.text.sm)
                .text_color(t.colors.text_danger)
                .child(Text::new(key).resolve()),
        )
        .child(small_button(
            id.to_owned(),
            Key::StandRetry,
            false,
            move |_, cx| {
                me.update(cx, again).ok();
            },
        ))
        .into_any_element()
}
