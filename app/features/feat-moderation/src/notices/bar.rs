//! The rows of the bar drawn: a warning, the join alarm and their buttons.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};
use owncord_client::moderation::ModerationError;
use owncord_client::standing::OwnAction;
use owncord_client::types::{JoinAlarm, SessionId};
use owncord_ui::components::body_text;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, ThemeTokens, UserText, time_text};
use owncord_viewmodel::server_time_label;

use super::{Lock, Notices};

impl Notices {
    pub(super) fn row(
        &self,
        session: SessionId,
        server: Option<SharedString>,
        warning: &OwnAction,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let id = warning.id;
        let m = self.models.read(cx);
        let time = server_time_label(&warning.created_at.0, m.times.read(cx), m.tz())
            .map(time_text)
            .unwrap_or_default();
        let title = match server {
            Some(name) => Text::new(Key::NoticeTitleOn).arg("server", name),
            None => Text::new(Key::NoticeTitle),
        };
        let reason = if warning.reason.is_empty() {
            Text::new(Key::StandNoReason)
        } else {
            Text::new(Key::StandReason).arg("reason", body_text(&warning.reason))
        };
        let sending = self.sending.contains(&(session, id));
        let refused = self.refused.contains(&(session, id));
        let label = if sending {
            Key::NoticeAcknowledging
        } else {
            Key::NoticeAcknowledge
        };
        let (me, view) = (cx.weak_entity(), cx.weak_entity());
        let name = format!("{}-{id}", session.get());
        let issued = Text::new(Key::NoticeIssued).arg("time", time);
        Bar {
            name: format!("notice-{name}"),
            title,
            beside: Some(issued),
            line: Some(reason),
            failed: refused.then(|| (format!("notice-refused-{name}"), Key::NoticeRefused)),
            buttons: vec![
                button(
                    format!("notice-ack-{name}"),
                    (ButtonKind::Primary, label),
                    sending,
                    move |_, cx| {
                        me.update(cx, |this, cx| this.acknowledge(session, id, cx))
                            .ok();
                    },
                ),
                button(
                    format!("notice-view-{name}"),
                    (ButtonKind::Ghost, Key::NoticeView),
                    false,
                    move |_, cx| {
                        view.update(cx, |this, cx| this.view_in_settings(session, cx))
                            .ok();
                    },
                ),
            ],
        }
        .draw(&t)
    }

    pub(super) fn alarm_row(
        &self,
        session: SessionId,
        server: Option<SharedString>,
        (nth, alarm): (u64, JoinAlarm),
        lock: Lock,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let window = match alarm.minutes {
            1 => Text::new(Key::AlarmMinute),
            n => Text::new(Key::AlarmMinutes).arg("count", n.to_string()),
        };
        let title = match server {
            Some(name) => Text::new(Key::AlarmTitleOn).arg("server", name),
            None => Text::new(Key::AlarmTitle),
        };
        let locked = alarm.lockdown || lock == Lock::On(nth);
        let asked = matches!(lock, Lock::Asked(_));
        let name = session.get();
        let me = cx.weak_entity();
        let mut buttons = Vec::new();
        if !locked && self.actions.may_lock_down(session, cx) {
            let me = me.clone();
            let label = if asked {
                Key::AlarmLocking
            } else {
                Key::AlarmLock
            };
            buttons.push(button(
                format!("alarm-lock-{name}"),
                (ButtonKind::Primary, label),
                asked,
                move |_, cx| {
                    me.update(cx, |this, cx| this.lock_down(session, nth, cx))
                        .ok();
                },
            ));
        }
        let actions = Rc::clone(&self.actions);
        buttons.push(button(
            format!("alarm-review-{name}"),
            (ButtonKind::Ghost, Key::AlarmReview),
            false,
            move |_, cx| actions.review_members(session, cx),
        ));
        buttons.push(button(
            format!("alarm-dismiss-{name}"),
            (ButtonKind::Ghost, Key::AlarmDismiss),
            false,
            move |_, cx| {
                me.update(cx, |this, cx| this.dismiss(session, nth, cx))
                    .ok();
            },
        ));
        let failed = match lock {
            Lock::Failed(at, ModerationError::Unconfirmed) if at == nth => {
                Some(("unconfirmed", Key::AlarmLockUnconfirmed))
            }
            Lock::Failed(at, _) if at == nth => Some(("failed", Key::AlarmLockFailed)),
            _ => None,
        };
        Bar {
            name: format!("alarm-{name}"),
            title: title
                .arg("count", alarm.count.to_string())
                .arg("window", window.resolve()),
            beside: None,
            line: locked.then(|| Text::new(Key::AlarmLocked)),
            failed: failed.map(|(id, key)| (format!("alarm-{id}-{name}"), key)),
            buttons,
        }
        .draw(&t)
    }
}

/// One row of the bar.
struct Bar {
    name: String,
    title: Text,
    /// Small, after the title.
    beside: Option<Text>,
    line: Option<Text>,
    failed: Option<(String, Key)>,
    buttons: Vec<AnyElement>,
}

impl Bar {
    fn draw(self, t: &ThemeTokens) -> AnyElement {
        let c = t.colors;
        let name = self.name;
        let title = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap_x(t.space.s2)
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(self.title.resolve()),
            )
            .children((self.beside).map(|x| div().text_color(c.text_muted).child(x.resolve())));
        let failed = self.failed.map(|(name, key)| {
            div()
                .debug_selector(move || name)
                .text_color(c.text_danger)
                .child(Text::new(key).resolve())
        });
        let buttons = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .children(self.buttons);
        div()
            .debug_selector(move || name)
            .px(t.space.s4)
            .py(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s3)
            .border_b_1()
            .border_color(c.yellow.opacity(0.4))
            .bg(c.yellow.opacity(0.12))
            .child(
                icon(IconName::TriangleAlert)
                    .flex_none()
                    .size(px(20.))
                    .text_color(c.text_warning),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(t.text.sm)
                    .text_color(c.text_normal)
                    .child(title)
                    .children(self.line.map(|x| x.resolve()))
                    .children(failed),
            )
            .child(buttons)
            .into_any_element()
    }
}

fn button(
    id: String,
    (kind, label): (ButtonKind, Key),
    busy: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let selector = id.clone();
    let button = Button::new(SharedString::from(id), kind, Text::new(label))
        .small()
        .loading(busy)
        .on_click(on_click);
    div()
        .debug_selector(move || selector)
        .child(button)
        .into_any_element()
}
