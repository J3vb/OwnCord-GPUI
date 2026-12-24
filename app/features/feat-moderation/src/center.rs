//! The Moderation Center (`docs/design/UI-116.md`): two tabs, each with its
//! list on the left and the open item on the right.
//!
//! One view is one visit to one server: it holds the only copy of what it
//! reads, so closing it drops every report, note and name. What the user
//! typed and did not send waits in [`owncord_viewmodel::ComposerDrafts`].

mod acts;
mod appeal_view;
pub mod appeals;
mod evidence;
mod history;
mod keys;
mod list;
mod notes;
pub(crate) mod page;
pub mod queue;
mod report_view;
pub mod reports;
pub mod words;

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Window, div,
};
use owncord_client::moderation::{Decision, ModerationApi, Outcome};
use owncord_client::types::{ModerationChanges, SessionId, UserId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{
    Button, ButtonKind, ComposerEditor, ComposerEvent, Key, OverlayHost, RowFocus, Text, Theme,
    VirtualRows,
};
use owncord_viewmodel::ViewModels;

use self::list::Drafts;
use crate::ModerationActions;
use crate::center::appeals::Appeals;
use crate::center::queue::{Queue, QueueEvent};
use crate::center::reports::Reports;
use crate::center::words::Names;
use crate::parts::{OnUse, hint_key};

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
    /// The unsent note of the open report, kept as it is typed, and how it
    /// will be closed.
    pub(crate) note: ComposerEditor,
    pub(crate) outcome: Option<Outcome>,
    /// The unsent decision of the open appeal.
    pub(crate) decision: Option<Decision>,
    pub(crate) decision_note: ComposerEditor,
    pub(crate) missing: Option<Missing>,
    pub(crate) outcome_focus: Vec<FocusHandle>,
    pub(crate) decision_focus: Vec<FocusHandle>,
    focus: FocusHandle,
    /// The keyboard on the rows of the list.
    keys: RowFocus,
    /// Those rows; the first is `None` while it says that it could not be
    /// read again.
    rows: VirtualRows<Option<String>>,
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
            cx.on_focus_lost(window, Self::keep_keyboard),
        ];
        subscriptions.extend(Self::follow_queue(&reports, window, cx));
        for (tab, field) in [(Tab::Reports, &note), (Tab::Appeals, &decision_note)] {
            subscriptions.push(
                field.subscribe(window, cx, move |this: &mut Self, ev, _, cx| {
                    if matches!(ev, ComposerEvent::Changed) {
                        this.keep_note(tab, cx);
                        if this.missing.take().is_some() {
                            cx.notify();
                        }
                    }
                }),
            );
        }
        let seen = queues.read(cx).changes(session);
        let stops = |n| (0..n).map(|_| cx.focus_handle().tab_stop(true)).collect();
        let focus = cx.focus_handle();
        Self {
            outcome_focus: stops(3),
            decision_focus: stops(2),
            keys: RowFocus::within(focus.clone()),
            focus,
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
            rows: VirtualRows::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Draws again with `queue`, shows with each item what was typed for it,
    /// and locks what can't be sent any more.
    fn follow_queue<S: Drafts>(
        queue: &Entity<Queue<S>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 2] {
        [
            cx.observe_in(queue, window, |this, _, window, cx| {
                S::lock(this, window, cx);
                cx.notify();
            }),
            cx.subscribe_in(queue, window, |this, _, event, window, cx| match event {
                QueueEvent::Moved => S::moved(this, window, cx),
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
        let drafts = self.models.read(cx).drafts.clone();
        drafts.update(cx, |d, _| d.drop_notes(self.session));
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
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .bg(t.colors.bg_primary)
            .child(self.head(cx))
            .child(self.tabs(cx))
            .child(body)
    }
}
