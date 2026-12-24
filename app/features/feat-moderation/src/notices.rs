//! The warnings the user has not acknowledged yet and, for moderators, the
//! alarm about many new accounts (UI-119), in a bar under the
//! top bar: on every screen, from every signed-in server.
//!
//! A warning leaves only when the server knows it was read. What the bar
//! shows is read from the server and kept while it shows (D-320).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, div, px,
};
use owncord_client::moderation::{ActionKind, ModerationError};
use owncord_client::standing::OwnAction;
use owncord_client::types::{JoinAlarm, SessionId};
use owncord_ui::components::body_text;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, ThemeTokens, UserText, time_text};
use owncord_viewmodel::{SettingsTab, ViewModels, server_time_label};

use crate::{MemberActions, ask};

/// What the bar asks of the app.
pub trait NoticeActions: MemberActions {
    /// Whether the user may refuse new accounts on `session`.
    fn may_lock_down(&self, session: SessionId, cx: &App) -> bool;

    /// Opens the server's own page with its newest members.
    fn review_members(&self, session: SessionId, cx: &mut App);
}

/// How long a read that failed waits before it is tried again; twice as
/// long each time, up to sixteen times this.
const RETRY: Duration = Duration::from_secs(30);

/// The warnings of one session.
#[derive(Default)]
struct Own {
    /// The change counter at the last read.
    seen: u64,
    /// Counts the reads: only the last one's answer counts.
    asked: u64,
    failures: u32,
    /// Oldest first.
    warnings: Vec<OwnAction>,
    retry: Option<Task<()>>,
    /// The number of the last alarm that was dismissed.
    dismissed: u64,
    lock: Lock,
}

/// The lockdown asked for from the bar, and at which alarm.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Lock {
    #[default]
    No,
    Asked(u64),
    On(u64),
    Failed(u64, ModerationError),
}

/// The bar. It draws nothing while there is nothing to say.
pub struct Notices {
    models: Entity<ViewModels>,
    actions: Rc<dyn NoticeActions>,
    own: HashMap<SessionId, Own>,
    sending: HashSet<(SessionId, i64)>,
    refused: HashSet<(SessionId, i64)>,
    _changes: [Subscription; 2],
}

impl Notices {
    /// The bar over `models`, from now until the app ends.
    pub fn start(
        models: Entity<ViewModels>,
        actions: Rc<dyn NoticeActions>,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let m = models.read(cx);
            let (signals, servers) = (m.moderation_signals.clone(), m.servers.clone());
            let mut this = Self {
                models,
                actions,
                own: HashMap::new(),
                sending: HashSet::new(),
                refused: HashSet::new(),
                _changes: [
                    cx.observe(&signals, |this: &mut Self, _, cx| this.look(cx)),
                    cx.observe(&servers, |this: &mut Self, _, cx| this.look(cx)),
                ],
            };
            this.look(cx);
            this
        })
    }

    /// Reads the sessions whose standing may have changed and forgets the
    /// ones that are gone.
    fn look(&mut self, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let signals = m.moderation_signals.read(cx);
        let entries = m.servers.read(cx).entries().iter();
        // Before its first connection a session has nothing to read.
        let now: HashMap<SessionId, u64> = entries
            .filter_map(|e| e.session)
            .map(|s| (s, signals.changes(s).own))
            .filter(|(_, own)| *own > 0)
            .collect();
        self.own.retain(|s, _| now.contains_key(s));
        self.sending.retain(|(s, _)| now.contains_key(s));
        self.refused.retain(|(s, _)| now.contains_key(s));
        for (session, own) in now {
            let known = self.own.entry(session).or_default();
            if known.seen != own {
                known.seen = own;
                known.failures = 0;
                self.read(session, cx);
            }
        }
        cx.notify();
    }

    fn read(&mut self, session: SessionId, cx: &mut Context<Self>) {
        let Some(own) = self.own.get_mut(&session) else {
            return;
        };
        own.asked += 1;
        own.retry = None;
        let asked = own.asked;
        let Some(api) = self.actions.standing(session, cx) else {
            return;
        };
        let answer = ask(&*self.actions, async move { api.history().await }, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| this.land(session, asked, answer, cx))
                .ok();
        })
        .detach();
    }

    fn land(
        &mut self,
        session: SessionId,
        asked: u64,
        answer: Result<Vec<OwnAction>, ModerationError>,
        cx: &mut Context<Self>,
    ) {
        let Some(own) = self.own.get_mut(&session).filter(|o| o.asked == asked) else {
            return;
        };
        match answer {
            Ok(rows) => {
                own.failures = 0;
                own.warnings = rows
                    .into_iter()
                    .filter(|a| a.kind == ActionKind::Warning && a.acknowledged_at.is_none())
                    .collect();
                own.warnings.sort_by_key(|a| a.id);
            }
            // This server has no such list, or not for this user.
            Err(ModerationError::Gone | ModerationError::Forbidden) => own.warnings.clear(),
            Err(_) => {
                let wait = RETRY * (1 << own.failures.min(4));
                own.failures += 1;
                let timer = cx.background_executor().timer(wait);
                own.retry = Some(cx.spawn(async move |this, cx| {
                    timer.await;
                    this.update(cx, |this, cx| this.read(session, cx)).ok();
                }));
            }
        }
        cx.notify();
    }

    fn acknowledge(&mut self, session: SessionId, id: i64, cx: &mut Context<Self>) {
        let Some(api) = self.actions.standing(session, cx) else {
            return;
        };
        if !self.sending.insert((session, id)) {
            return;
        }
        self.refused.remove(&(session, id));
        cx.notify();
        let answer = ask(&*self.actions, async move { api.acknowledge(id).await }, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                // The session ended meanwhile.
                if !this.sending.remove(&(session, id)) {
                    return;
                }
                // `Gone`: acknowledged before, on another device.
                if matches!(answer, Ok(()) | Err(ModerationError::Gone)) {
                    if let Some(own) = this.own.get_mut(&session) {
                        own.warnings.retain(|w| w.id != id);
                    }
                    let signals = this.models.read(cx).moderation_signals.clone();
                    signals.update(cx, |s, cx| {
                        s.own_changed(session);
                        cx.notify();
                    });
                } else {
                    this.refused.insert((session, id));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn lock_down(&mut self, session: SessionId, nth: u64, cx: &mut Context<Self>) {
        let Some(own) = self.own.get_mut(&session) else {
            return;
        };
        if matches!(own.lock, Lock::Asked(_)) {
            return;
        }
        let Some(api) = self.actions.members(session, cx) else {
            return;
        };
        own.lock = Lock::Asked(nth);
        cx.notify();
        let answer = ask(&*self.actions, async move { api.lock_down().await }, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Some(own) = this.own.get_mut(&session) {
                    own.lock = match answer {
                        Ok(()) => Lock::On(nth),
                        Err(e) => Lock::Failed(nth, e),
                    };
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn dismiss(&mut self, session: SessionId, nth: u64, cx: &mut Context<Self>) {
        if let Some(own) = self.own.get_mut(&session) {
            own.dismissed = nth;
        }
        cx.notify();
    }

    fn view_in_settings(&self, session: SessionId, cx: &mut App) {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            // The page is about the server on screen.
            n.open_server(session);
            n.open_settings(SettingsTab::PrivacySafety);
            cx.notify();
        });
    }

    fn row(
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

    fn alarm_row(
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

impl Render for Notices {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = self.models.read(cx);
        let signals = m.moderation_signals.read(cx);
        let servers = m.servers.read(cx).entries();
        let several = servers.iter().filter(|e| e.session.is_some()).count() > 1;
        let mut alarms = Vec::new();
        let mut warnings = Vec::new();
        for (session, e) in (servers.iter()).filter_map(|e| Some((e.session?, e))) {
            let Some(own) = self.own.get(&session) else {
                continue;
            };
            let name = several.then(|| {
                let name = owncord_ui::streamer::server_text(&e.key, &e.name, cx);
                UserText::new(name).0
            });
            let changes = signals.changes(session);
            if let Some(alarm) = changes.alarm.filter(|_| changes.alarms > own.dismissed) {
                alarms.push((session, name.clone(), (changes.alarms, alarm), own.lock));
            }
            let own = own.warnings.iter();
            warnings.extend(own.map(|w| (session, name.clone(), w.clone())));
        }
        let mut rows = Vec::new();
        for (session, server, alarm, lock) in alarms {
            rows.push(self.alarm_row(session, server, alarm, lock, cx));
        }
        for (session, server, w) in warnings {
            rows.push(self.row(session, server, &w, cx));
        }
        let background = Theme::of(cx).colors.bg_secondary;
        div()
            .id("moderation-notices")
            .flex_none()
            .w_full()
            // Many warnings scroll: the app below stays in reach.
            .max_h(window.viewport_size().height * 0.4)
            .overflow_y_scroll()
            .bg(background)
            .children(rows)
    }
}
