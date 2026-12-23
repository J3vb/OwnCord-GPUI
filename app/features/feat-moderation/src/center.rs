//! The Moderation Center (`docs/design/UI-116.md`): two tabs, each with its
//! list on the left and the open item on the right.
//!
//! One view is one visit to one server: it holds the only copy of what it
//! reads, so closing it drops every report, note and name.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::moderation::{Decision, ModerationApi, Outcome, QueueState};
use owncord_client::types::{ModerationChanges, SessionId, UserId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{
    Button, ButtonKind, ComposerEditor, ComposerEvent, Key, MenuItem, OverlayHost, Text, Theme,
};
use owncord_viewmodel::ViewModels;

use crate::ModerationActions;
use crate::appeals::{AppealWrite, Appeals};
use crate::parts::{OnUse, button, hint_key, pill};
use crate::queue::{Load, Queue, QueueEvent, Said, Source};
use crate::reports::{ReportWrite, Reports};
use crate::words::{
    APPEAL_FILTERS, Names, REPORT_FILTERS, appeal_done, appeal_refused, listed_name, report_done,
    report_refused,
};
use owncord_ui::moderation_words::report_title;

/// The width of the list.
const LIST: f32 = 280.;

/// The tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// What members reported.
    Reports,
    /// What members appealed.
    Appeals,
}

/// The center was closed.
#[derive(Debug)]
pub struct Closed;

/// A field that was sent without what it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Missing {
    Note(Key),
    Outcome,
    Decision,
    DecisionNote,
}

/// The view.
pub struct ModerationCenter {
    pub(crate) models: Entity<ViewModels>,
    pub(crate) actions: Rc<dyn ModerationActions>,
    pub(crate) overlay: Entity<OverlayHost>,
    pub(crate) session: SessionId,
    pub(crate) me: Option<UserId>,
    api: Arc<dyn ModerationApi>,
    tab: Tab,
    pub(crate) reports: Entity<Queue<Reports>>,
    /// Read when the tab is opened the first time.
    pub(crate) appeals: Option<Entity<Queue<Appeals>>>,
    seen: ModerationChanges,
    /// The unsent note of the open report, and how it will be closed.
    pub(crate) note: ComposerEditor,
    pub(crate) outcome: Option<Outcome>,
    /// The unsent decision of the open appeal.
    pub(crate) decision: Option<Decision>,
    pub(crate) decision_note: ComposerEditor,
    pub(crate) missing: Option<Missing>,
    pub(crate) outcome_focus: Vec<FocusHandle>,
    pub(crate) decision_focus: Vec<FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Closed> for ModerationCenter {}

impl ModerationCenter {
    /// The center of `session`; it asks on `overlay` before it acts. `None`
    /// when the user is not signed in there.
    pub fn open(
        session: SessionId,
        models: &Entity<ViewModels>,
        actions: Rc<dyn ModerationActions>,
        overlay: Entity<OverlayHost>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let api = actions.api(session, cx)?;
        Some(cx.new(|cx| Self::new(session, models.clone(), actions, api, overlay, window, cx)))
    }

    fn new(
        session: SessionId,
        models: Entity<ViewModels>,
        actions: Rc<dyn ModerationActions>,
        api: Arc<dyn ModerationApi>,
        overlay: Entity<OverlayHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let reports = cx.new(|cx| Queue::new(Arc::clone(&api), Rc::clone(&actions), cx));
        let (queues, me) = {
            let m = models.read(cx);
            (m.moderation_signals.clone(), m.me(session, cx))
        };
        let area = |key, window: &mut Window, cx: &mut Context<Self>| {
            ComposerEditor::area(Text::new(key), 2, 8, window, cx)
        };
        let note = area(Key::ModNotePlaceholder, window, cx);
        let decision_note = area(Key::ModDecisionNote, window, cx);
        let mut subscriptions = vec![
            cx.observe(&models, |_, _, cx| cx.notify()),
            cx.observe(&queues, |this, _, cx| this.queues_moved(cx)),
        ];
        subscriptions.extend(Self::follow_queue(&reports, window, cx));
        for field in [&note, &decision_note] {
            subscriptions.push(field.subscribe(window, cx, |this: &mut Self, ev, _, cx| {
                if matches!(ev, ComposerEvent::Changed) && this.missing.take().is_some() {
                    cx.notify();
                }
            }));
        }
        let seen = queues.read(cx).changes(session);
        let stops = |n| (0..n).map(|_| cx.focus_handle().tab_stop(true)).collect();
        Self {
            outcome_focus: stops(3),
            decision_focus: stops(2),
            models,
            actions,
            overlay,
            session,
            me,
            api,
            tab: Tab::Reports,
            reports,
            appeals: None,
            seen,
            note,
            outcome: None,
            decision: None,
            decision_note,
            missing: None,
            _subscriptions: subscriptions,
        }
    }

    /// Draws again with `queue` and clears what was typed for an item that
    /// is not open any more.
    fn follow_queue<S: Drafts>(
        queue: &Entity<Queue<S>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 2] {
        [
            cx.observe(queue, |_, _, cx| cx.notify()),
            cx.subscribe_in(queue, window, |this, _, event, window, cx| match event {
                QueueEvent::Moved => S::forget(this, window, cx),
                QueueEvent::Done(write) => S::sent(this, write, window, cx),
                QueueEvent::Denied => this.denied(cx),
            }),
        ]
    }

    /// One tab lost the right: so did the other.
    fn denied(&mut self, cx: &mut Context<Self>) {
        self.reports.update(cx, |q, cx| q.deny(cx));
        if let Some(appeals) = &self.appeals {
            appeals.update(cx, |q, cx| q.deny(cx));
        }
        cx.notify();
    }

    fn queues_moved(&mut self, cx: &mut Context<Self>) {
        let now = (self.models.read(cx).moderation_signals.read(cx)).changes(self.session);
        let before = std::mem::replace(&mut self.seen, now);
        if now.reports != before.reports {
            self.reports.update(cx, Queue::moved);
        }
        if let Some(appeals) = self
            .appeals
            .as_ref()
            .filter(|_| now.appeals != before.appeals)
        {
            appeals.update(cx, Queue::moved);
        }
    }

    /// The tab that shows.
    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// Shows `tab`.
    pub fn show_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        self.missing = None;
        if tab == Tab::Appeals && self.appeals.is_none() && !self.reports.read(cx).denied() {
            let (api, actions) = (Arc::clone(&self.api), Rc::clone(&self.actions));
            let appeals = cx.new(|cx| Queue::new(api, actions, cx));
            let follow = Self::follow_queue(&appeals, window, cx);
            self._subscriptions.extend(follow);
            self.appeals = Some(appeals);
        }
        cx.notify();
    }

    /// Opens the report behind an appeal.
    pub(crate) fn open_report(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.show_tab(Tab::Reports, window, cx);
        self.reports.update(cx, |q, cx| q.open(id, cx));
    }

    /// Runs `f` on the view.
    pub(crate) fn on_use(
        cx: &Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> OnUse {
        let me = cx.weak_entity();
        Rc::new(move |window, cx| {
            me.update(cx, |this, cx| f(this, window, cx)).ok();
        })
    }

    /// Names and times on this server.
    pub(crate) fn names(&self) -> Names<'_> {
        Names {
            models: &self.models,
            session: self.session,
            me: self.me,
        }
    }

    fn head(&self, cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let close = Self::on_use(cx, |_, _, cx| cx.emit(Closed));
        div()
            .flex_none()
            .h(t.layout.header_height)
            .px(t.space.s4)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .border_b_1()
            .border_color(t.colors.border)
            .child(icon(IconName::Shield).text_color(t.colors.text_muted))
            .child(
                div()
                    .flex_1()
                    .text_size(t.text.md)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    .child(Text::new(Key::ModTitle).resolve()),
            )
            .child(
                div().debug_selector(|| "mod-close".into()).child(
                    Button::icon("mod-close", IconName::X, Text::new(Key::Close))
                        .small()
                        .on_click(move |window, cx| close(window, cx)),
                ),
            )
            .into_any_element()
    }

    fn tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let tabs = [
            (Tab::Reports, "mod-tab-reports", Key::ModReports),
            (Tab::Appeals, "mod-tab-appeals", Key::ModAppeals),
        ];
        div()
            .flex_none()
            .px(t.space.s3)
            .flex()
            .gap(t.space.s1)
            .border_b_1()
            .border_color(t.colors.border)
            .children(tabs.map(|(tab, id, label)| {
                let on = self.tab == tab;
                let run = Self::on_use(cx, move |this, window, cx| this.show_tab(tab, window, cx));
                div()
                    .debug_selector(move || id.into())
                    .py(t.space.s1)
                    .border_b_2()
                    .border_color(if on {
                        t.colors.accent
                    } else {
                        gpui::transparent_black()
                    })
                    .child(
                        Button::new(id, ButtonKind::Ghost, Text::new(label))
                            .small()
                            .on_click(move |window, cx| run(window, cx)),
                    )
            }))
            .into_any_element()
    }

    /// The list and the open item of one tab.
    fn queue<S: Drafts>(
        &self,
        queue: &Entity<Queue<S>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let list = self.list(queue, cx);
        let pane = self.pane(queue, window, cx);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(
                div()
                    .w(px(LIST))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .bg(t.colors.bg_secondary)
                    .border_r_1()
                    .border_color(t.colors.border)
                    .child(filter_menu(queue, cx))
                    .child(list),
            )
            .child(
                div()
                    .id("mod-pane")
                    .debug_selector(|| "mod-pane".into())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .p(t.space.s4)
                    .children(pane),
            )
            .into_any_element()
    }

    fn list<S: Drafts>(&self, queue: &Entity<Queue<S>>, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let q = queue.read(cx);
        let retry = || {
            let queue = queue.clone();
            button(
                "mod-list-retry",
                ButtonKind::Secondary,
                Key::ModRetry,
                None,
                false,
                Rc::new(move |_, cx| queue.update(cx, Queue::retry_list)),
            )
        };
        let note = div()
            .p(t.space.s3)
            .flex()
            .flex_col()
            .items_start()
            .gap(t.space.s2);
        let rows = match q.rows() {
            Load::Loading => return note.child(hint_key(Key::ModLoading, cx)).into_any_element(),
            Load::Failed => {
                return note
                    .child(hint_key(S::LIST_FAILED, cx))
                    .child(retry())
                    .into_any_element();
            }
            Load::Ready(rows) => rows,
        };
        let open = q.open_id();
        let lines: Vec<_> = rows
            .iter()
            .map(|row| self.line(queue, S::line(self, row, cx), open, cx))
            .collect();
        div()
            .id("mod-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .when(q.stale(), |d| {
                d.child(
                    div()
                        .p(t.space.s3)
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(t.space.s2)
                        .child(hint_key(S::LIST_FAILED, cx))
                        .child(retry()),
                )
            })
            .when(lines.is_empty(), |d| {
                d.child(note.child(hint_key(S::LIST_EMPTY, cx)))
            })
            .children(lines)
            .into_any_element()
    }

    fn line<S: Drafts>(
        &self,
        queue: &Entity<Queue<S>>,
        line: Line,
        open: Option<&str>,
        cx: &App,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let on = open == Some(line.id.as_str());
        let sel = format!("mod-row-{}", line.id);
        let (queue, id) = (queue.clone(), line.id.clone());
        let small = |text: SharedString, color| {
            div()
                .truncate()
                .text_size(t.text.xs)
                .text_color(color)
                .child(text)
        };
        div()
            .id(SharedString::from(sel.clone()))
            .debug_selector(move || sel.clone())
            .tab_index(0)
            .px(t.space.s3)
            .py(t.space.s2)
            .relative()
            .border_b_1()
            .border_color(c.border)
            .cursor_pointer()
            .when(on, |d| {
                let bar = div().absolute().left_0().top_0().bottom_0().w(px(2.));
                d.bg(c.bg_active).child(bar.bg(c.accent))
            })
            .when(!on, |d| d.hover(move |s| s.bg(c.bg_hover)))
            .focus_visible(move |s| s.bg(c.bg_hover).border_color(c.focus_ring))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(line.title),
                    )
                    .child(pill(line.state, cx)),
            )
            .children(line.who.map(|who| small(who, c.text_muted)))
            .child(small(line.time, c.text_faint))
            .on_click(move |_, _, cx| queue.update(cx, |q, cx| q.open(&id, cx)))
            .into_any_element()
    }

    /// What stands on the right.
    fn pane<S: Drafts>(
        &self,
        queue: &Entity<Queue<S>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let q = queue.read(cx);
        let said = q.said().and_then(S::say).map(|(key, good)| {
            div()
                .debug_selector(|| "mod-said".into())
                .mb(t.space.s3)
                .px(t.space.s3)
                .py(t.space.s2)
                .rounded(t.radius.sm)
                .bg(t.colors.bg_secondary)
                .border_l_2()
                .border_color(if good { t.colors.green } else { t.colors.red })
                .text_size(t.text.sm)
                .text_color(t.colors.text_normal)
                .child(Text::new(key).resolve())
                .into_any_element()
        });
        let mut out: Vec<_> = said.into_iter().collect();
        match q.detail() {
            None => out.push(hint_key(S::PICK, cx)),
            Some(Load::Loading) => out.push(hint_key(Key::ModLoading, cx)),
            Some(Load::Failed) => {
                let queue = queue.clone();
                out.push(hint_key(S::DETAIL_FAILED, cx));
                out.push(div().h(t.space.s2).into_any_element());
                out.push(button(
                    "mod-detail-retry",
                    ButtonKind::Secondary,
                    Key::ModRetry,
                    None,
                    false,
                    Rc::new(move |_, cx| queue.update(cx, Queue::retry_detail)),
                ));
            }
            Some(Load::Ready(_)) => {
                if q.outside_list() {
                    out.push(hint_key(Key::ModOutsideList, cx));
                }
                out.extend(S::draw(self, window, cx));
            }
        }
        out
    }
}

/// A row of a list.
pub(crate) struct Line {
    id: String,
    title: SharedString,
    who: Option<SharedString>,
    state: QueueState,
    time: SharedString,
}

/// What the screen needs of a tab beside its [`Source`].
pub(crate) trait Drafts: Source {
    const FILTERS: &'static [(Self::Filter, Key)];
    const LIST_FAILED: Key;
    const LIST_EMPTY: Key;
    const DETAIL_FAILED: Key;
    const PICK: Key;

    fn line(center: &ModerationCenter, row: &Self::Row, cx: &App) -> Line;
    /// The words for the last answer, and whether it is good news.
    fn say(said: &Said<Self>) -> Option<(Key, bool)>;
    /// The open item.
    fn draw(
        center: &ModerationCenter,
        window: &Window,
        cx: &mut Context<ModerationCenter>,
    ) -> Vec<AnyElement>;
    /// Another item is open: what was typed goes.
    fn forget(
        center: &mut ModerationCenter,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    );
    /// `write` worked: its own fields are empty again.
    fn sent(
        center: &mut ModerationCenter,
        write: &Self::Write,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    );
}

impl Drafts for Reports {
    const FILTERS: &'static [(Self::Filter, Key)] = &REPORT_FILTERS;
    const LIST_FAILED: Key = Key::ModReportsFailed;
    const LIST_EMPTY: Key = Key::ModReportsNone;
    const DETAIL_FAILED: Key = Key::ModReportFailed;
    const PICK: Key = Key::ModPickReport;

    fn line(center: &ModerationCenter, row: &Self::Row, cx: &App) -> Line {
        let who = Text::new(Key::ModReportWho)
            .arg("subject", listed_name(&row.subject_name))
            .arg("reporter", listed_name(&row.reporter_name));
        Line {
            id: row.id.clone(),
            title: report_title(row.target_type, row.reason),
            who: Some(who.resolve()),
            state: row.state,
            time: center.names().time(&row.created_at.0, cx),
        }
    }

    fn say(said: &Said<Self>) -> Option<(Key, bool)> {
        Some(match said {
            Said::Done(write, voice) => (report_done(write, *voice)?, true),
            Said::Refused(write, e) => (report_refused(write, *e), false),
            Said::Gone => (Key::ModReportGone, false),
            Said::OwnCase => (Key::ModRefusedOwn, false),
        })
    }

    fn draw(
        center: &ModerationCenter,
        window: &Window,
        cx: &mut Context<ModerationCenter>,
    ) -> Vec<AnyElement> {
        center.report(window, cx)
    }

    fn forget(
        center: &mut ModerationCenter,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    ) {
        center.note.set_value("", window, cx);
        center.outcome = None;
        center.missing = None;
    }

    fn sent(
        center: &mut ModerationCenter,
        write: &ReportWrite,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    ) {
        if matches!(write, ReportWrite::Note(_)) {
            center.note.set_value("", window, cx);
        }
    }
}

impl Drafts for Appeals {
    const FILTERS: &'static [(Self::Filter, Key)] = &APPEAL_FILTERS;
    const LIST_FAILED: Key = Key::ModAppealsFailed;
    const LIST_EMPTY: Key = Key::ModAppealsNone;
    const DETAIL_FAILED: Key = Key::ModAppealFailed;
    const PICK: Key = Key::ModPickAppeal;

    fn line(center: &ModerationCenter, row: &Self::Row, cx: &App) -> Line {
        let names = center.names();
        let from =
            Text::new(Key::ModAppealFrom).arg("name", names.both(row.appellant_id, None, cx));
        Line {
            id: row.id.clone(),
            title: from.resolve(),
            who: None,
            state: row.state,
            time: names.time(&row.created_at.0, cx),
        }
    }

    fn say(said: &Said<Self>) -> Option<(Key, bool)> {
        Some(match said {
            Said::Done(write, ()) => (appeal_done(write), true),
            Said::Refused(write, e) => (appeal_refused(write, *e), false),
            Said::Gone => (Key::ModAppealGone, false),
            Said::OwnCase => (Key::ModAppealOwn, false),
        })
    }

    fn draw(
        center: &ModerationCenter,
        window: &Window,
        cx: &mut Context<ModerationCenter>,
    ) -> Vec<AnyElement> {
        center.appeal(window, cx)
    }

    fn forget(
        center: &mut ModerationCenter,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    ) {
        center.decision = None;
        center.decision_note.set_value("", window, cx);
        center.missing = None;
    }

    fn sent(
        center: &mut ModerationCenter,
        write: &AppealWrite,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    ) {
        if matches!(write, AppealWrite::Decide(..)) {
            Self::forget(center, window, cx);
        }
    }
}

/// "Show" and the filter in use, with the others in a menu.
fn filter_menu<S: Drafts>(queue: &Entity<Queue<S>>, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let now = queue.read(cx).filter();
    let items = S::FILTERS.iter().map(|&(filter, label)| {
        let queue = queue.clone();
        MenuItem::new(Text::new(label), move |_, cx| {
            queue.update(cx, |q, cx| q.set_filter(filter, cx));
        })
        .picked(filter == now)
    });
    let label = (S::FILTERS.iter())
        .find(|(filter, _)| *filter == now)
        .map_or(Key::ModFilterActive, |(_, label)| *label);
    div()
        .flex_none()
        .px(t.space.s3)
        .py(t.space.s2)
        .flex()
        .items_center()
        .gap(t.space.s2)
        .border_b_1()
        .border_color(t.colors.border)
        .child(hint_key(Key::ModShow, cx))
        .child(
            div().debug_selector(|| "mod-filter".into()).child(
                Button::new("mod-filter", ButtonKind::Secondary, Text::new(label))
                    .small()
                    .caret()
                    .with_menu(items.collect()),
            ),
        )
        .into_any_element()
}

impl Render for ModerationCenter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let body = if self.reports.read(cx).denied() {
            div()
                .debug_selector(|| "mod-denied".into())
                .p(t.space.s4)
                .child(hint_key(Key::ModDenied, cx))
                .into_any_element()
        } else {
            match (self.tab, self.appeals.clone()) {
                (Tab::Appeals, Some(appeals)) => self.queue(&appeals, window, cx),
                _ => self.queue(&self.reports.clone(), window, cx),
            }
        };
        div()
            .debug_selector(|| "mod-center".into())
            .size_full()
            .flex()
            .flex_col()
            .bg(t.colors.bg_primary)
            .child(self.head(cx))
            .child(self.tabs(cx))
            .child(body)
    }
}
