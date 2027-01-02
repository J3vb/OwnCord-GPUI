//! The warnings the user has not acknowledged yet and, for moderators, the
//! alarm about many new accounts (UI-119), in a bar under the
//! top bar: on every screen, from every signed-in server.
//!
//! A warning leaves only when the server knows it was read. What the bar
//! shows is read from the server and kept while it shows (D-320).

mod bar;
mod timeout;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, div,
};
use owncord_bridge::ask;
use owncord_client::moderation::{ActionKind, ModerationError};
use owncord_client::standing::OwnAction;
use owncord_client::types::SessionId;
use owncord_ui::{Theme, UserText};
use owncord_viewmodel::{SettingsTab, ViewModels};

use crate::NoticeActions;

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
    /// The timeouts the last read had; `None` before the first.
    timeouts: Option<HashSet<i64>>,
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
        let answer = ask(
            cx,
            ModerationError::Failed,
            async move { api.history().await },
        );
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
        if self.own.get(&session).is_none_or(|o| o.asked != asked) {
            return;
        }
        if let Ok(rows) = &answer {
            self.tell_timeout(session, rows, cx);
        }
        let Some(own) = self.own.get_mut(&session) else {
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
        let answer = ask(cx, ModerationError::Failed, async move {
            api.acknowledge(id).await
        });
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
        let answer = ask(
            cx,
            ModerationError::Failed,
            async move { api.lock_down().await },
        );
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
            .max_h(owncord_ui::room(window).height * 0.4)
            .overflow_y_scroll()
            .bg(background)
            .children(rows)
    }
}
