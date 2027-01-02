//! The history of the open report: its steps and the actions taken.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::moderation::{ActionRow, ReportDetail, ReportEvent, ReportStep};
use owncord_ui::components::body_text;
use owncord_ui::moderation_words::{kind_key, outcome_key, reason_key};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::parse_server_time;

use crate::center::ModerationCenter;
use crate::parts::{hint, hint_key};

impl ModerationCenter {
    pub(super) fn history(&self, r: &ReportDetail, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let mut all: Vec<(Option<i64>, AnyElement)> = (r.events.iter())
            .map(|e| (parse_server_time(&e.created_at.0), self.step(r, e, cx)))
            .chain(
                (r.actions.iter())
                    .map(|a| (parse_server_time(&a.created_at.0), self.action(a, cx))),
            )
            .collect();
        // Both lists are in order already; a time that cannot be read keeps
        // its place at the start.
        all.sort_by_key(|(at, _)| *at);
        div()
            .debug_selector(|| "mod-history".into())
            .flex()
            .flex_col()
            .gap(t.space.s1)
            .child(hint_key(Key::ModHistoryHint, cx))
            .when(all.is_empty(), |d| {
                d.child(hint_key(Key::ModHistoryNone, cx))
            })
            .children(all.into_iter().map(|(_, line)| line))
            .into_any_element()
    }

    fn step(&self, r: &ReportDetail, e: &ReportEvent, cx: &App) -> AnyElement {
        let names = self.names();
        let by = |key| Text::new(key).arg("name", names.short(e.actor_id, cx));
        let what = match e.action {
            ReportStep::Created => Text::new(Key::ModHistorySent)
                .arg("reason", Text::new(reason_key(r.reason)).resolve()),
            ReportStep::Assigned => by(Key::ModHistoryTaken),
            ReportStep::Noted => by(Key::ModHistoryNoted),
            ReportStep::Closed => by(Key::ModHistoryClosed)
                .arg("outcome", Text::new(outcome_key(r.outcome)).resolve()),
            ReportStep::Unknown => by(Key::ModHistoryOther),
        };
        self.history_line(&what, &e.created_at.0, cx)
    }

    fn action(&self, a: &ActionRow, cx: &App) -> AnyElement {
        let names = self.names();
        let what = Text::new(Key::ModHistoryAction)
            .arg("name", names.short(a.actor_id, cx))
            .arg("action", Text::new(kind_key(a.kind)).resolve());
        let reason = (!a.reason.is_empty())
            .then(|| Text::new(Key::ModHistoryReason).arg("reason", body_text(&a.reason)));
        let end = match (&a.lifted_at, &a.expires_at) {
            (Some(at), _) => Some((Key::ModHistoryLifted, at)),
            (None, Some(at)) => Some((Key::ModHistoryUntil, at)),
            (None, None) => None,
        }
        .map(|(key, at)| Text::new(key).arg("time", names.time(&at.0, cx)));
        div()
            .child(self.history_line(&what, &a.created_at.0, cx))
            .children(
                (reason.into_iter().chain(end))
                    .map(|line| div().pl(px(12.)).child(hint(line.resolve(), cx))),
            )
            .into_any_element()
    }

    fn history_line(&self, what: &Text, at: &str, cx: &App) -> AnyElement {
        let line = Text::new(Key::ModHistoryLine)
            .arg("what", what.resolve())
            .arg("time", self.names().time(at, cx));
        hint(line.resolve(), cx)
    }
}
