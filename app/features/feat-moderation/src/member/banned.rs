//! The banned members of the server on screen, under its member list, for
//! who may ban: they left the list, so there is no other place to undo it.
//! Ported from J3vb/OwnCord `Client/src/features/members/memberPanel.ts`
//! (AGPL-3.0).

use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, div, px,
};
use owncord_bridge::ask;
use owncord_client::member_actions::BannedMember;
use owncord_client::moderation::ModerationError;
use owncord_client::types::{SessionId, UserId};
use owncord_ui::components::section_label;
use owncord_ui::kit::tooltip;
use owncord_ui::{Button, ButtonKind, CappedRows, Key, Text, Theme};
use owncord_viewmodel::{ConnectionBadge, Right, ViewModels, now_unix, parse_rfc3339};

use crate::MemberActions;
use crate::member::{Member, unban};
use crate::parts::both_names;

/// Past this height the list scrolls: the members keep most of the column.
const MAX_HEIGHT: f32 = 200.;
/// A row is higher than this: it holds a line of text or a button.
const LEAST_ROW: f32 = 18.;
/// The least time between two reads. In a raid somebody comes or goes every
/// moment, and each may mean another ban.
const PAUSE: Duration = Duration::from_secs(3);
/// How long after a read that failed the list is asked for again.
const RETRY: Duration = Duration::from_secs(30);

/// What the list was read for. Somebody banned leaves the members and
/// somebody unbanned comes back, so another count or sum means another ban
/// may be in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    session: SessionId,
    members: usize,
    sum: i64,
}

/// A ban of the list, and when it ends (Unix seconds).
#[derive(Clone, PartialEq)]
struct Banned {
    row: BannedMember,
    /// `None` for good, or for a time this build cannot read.
    end: Option<i64>,
}

impl Banned {
    fn new(row: BannedMember) -> Self {
        let end = row.ban_expires.as_ref();
        let end = end.and_then(|t| parse_rfc3339(&t.0));
        Self { row, end }
    }

    /// Whether it still holds: the server keeps listing one that ran out.
    fn holds(&self, now: i64) -> bool {
        self.end.is_none_or(|end| end > now)
    }
}

/// The section. It draws nothing while nobody is banned.
pub struct BannedList {
    models: Entity<ViewModels>,
    actions: Rc<dyn MemberActions>,
    seen: Option<Seen>,
    /// Counts the reads: only the last one's answer counts.
    asked: u64,
    /// A read is on its way or just landed; a change meanwhile asks once
    /// more after it.
    reading: bool,
    again: bool,
    /// The last read failed: [`RETRY`] or the next connection asks again.
    failed: bool,
    /// Whether the server was connected at the last look.
    connected: bool,
    pause: Option<Task<()>>,
    /// Asks again after a read that failed.
    retry: Option<Task<()>>,
    rows: Rc<[Banned]>,
    drawn: CappedRows<UserId>,
    scroll: ScrollHandle,
    sending: HashSet<UserId>,
    _changes: [Subscription; 4],
}

impl BannedList {
    /// The section for the server on screen.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn MemberActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (members, navigator) = (m.shown_members().clone(), m.navigator.clone());
        let servers = m.servers.clone();
        let mut this = Self {
            _changes: [
                cx.observe(&models, |this, _, cx| this.look(cx)),
                cx.observe(&members, |this, _, cx| this.look(cx)),
                cx.observe(&navigator, |this, _, cx| this.look(cx)),
                cx.observe(&servers, |this, _, cx| this.look(cx)),
            ],
            models,
            actions,
            seen: None,
            asked: 0,
            reading: false,
            again: false,
            failed: false,
            connected: false,
            pause: None,
            retry: None,
            rows: Rc::default(),
            drawn: CappedRows::default(),
            scroll: ScrollHandle::new(),
            sending: HashSet::new(),
        };
        this.look(cx);
        this
    }

    /// The server on screen, while the user may ban there.
    fn wanted(&self, cx: &Context<Self>) -> Option<Seen> {
        let m = self.models.read(cx);
        let session = m.navigator.read(cx).session()?;
        if !m.rights(session, cx).has(Right::BAN_MEMBERS) {
            return None;
        }
        let members = m.members_of(session, cx)?.members();
        let sum = members
            .iter()
            .fold(0_i64, |sum, m| sum.wrapping_add(m.user.get()));
        Some(Seen {
            session,
            members: members.len(),
            sum,
        })
    }

    fn connected(&self, session: SessionId, cx: &Context<Self>) -> bool {
        let servers = self.models.read(cx).servers.read(cx);
        (servers.entry(session)).is_some_and(|e| e.badge == ConnectionBadge::Connected)
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let now = self.wanted(cx);
        let connected = now.is_some_and(|s| self.connected(s.session, cx));
        let was_connected = std::mem::replace(&mut self.connected, connected);
        if now == self.seen {
            // A read still under way was sent over the lost connection.
            if connected && !was_connected && (self.failed || self.reading) {
                self.pause = None;
                self.read(cx);
            }
            return;
        }
        let before = std::mem::replace(&mut self.seen, now);
        if before.map(|s| s.session) != now.map(|s| s.session) {
            self.rows = Rc::default();
            self.sending.clear();
            self.asked += 1;
            self.reading = false;
            self.failed = false;
            self.pause = None;
            self.retry = None;
            cx.notify();
        }
        self.read(cx);
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.seen.map(|s| s.session) else {
            return;
        };
        if self.reading || self.pause.is_some() {
            self.again = true;
            return;
        }
        let Some(api) = self.actions.members(session, cx) else {
            return;
        };
        self.asked += 1;
        self.reading = true;
        self.again = false;
        self.retry = None;
        let asked = self.asked;
        let answer = ask(
            cx,
            ModerationError::Failed,
            async move { api.banned().await },
        );
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| this.land(asked, answer, cx))
                .ok();
        })
        .detach();
    }

    /// A read that failed keeps what was there: a while later, the next change
    /// or the next connection asks again.
    fn land(
        &mut self,
        asked: u64,
        answer: Result<Vec<BannedMember>, ModerationError>,
        cx: &mut Context<Self>,
    ) {
        if asked != self.asked {
            return;
        }
        self.reading = false;
        self.failed = answer.is_err();
        let busy = matches!(
            answer,
            Err(ModerationError::RateLimited | ModerationError::Failed)
        );
        if let Ok(rows) = answer {
            let rows: Rc<[Banned]> = rows.into_iter().map(Banned::new).collect();
            if rows != self.rows {
                self.rows = rows;
                cx.notify();
            }
        }
        self.pause = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            this.update(cx, |this, cx| {
                this.pause = None;
                if this.again {
                    this.read(cx);
                }
            })
            .ok();
        }));
        self.retry = busy.then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(RETRY).await;
                this.update(cx, |this, cx| {
                    if this.connected {
                        this.read(cx);
                    }
                })
                .ok();
            })
        });
    }

    fn unban(&mut self, user: UserId, name: SharedString, cx: &mut Context<Self>) {
        let Some(session) = self.seen.map(|s| s.session) else {
            return;
        };
        if !self.sending.insert(user) {
            return;
        }
        cx.notify();
        let member = Member {
            session,
            user,
            name,
        };
        let done = unban(&self.actions, &member, cx);
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                if this.seen.is_some_and(|s| s.session == session) {
                    this.sending.remove(&user);
                    if done {
                        let left = this.rows.iter().filter(|r| r.row.id != user);
                        this.rows = left.cloned().collect();
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(Banned { row, .. }) = self.rows.get(at) else {
            return div().into_any_element();
        };
        let t = *Theme::of(cx);
        let id = row.id;
        let name = both_names(row.shown_name(), &row.username);
        let may = (self.seen).is_some_and(|s| {
            let m = self.models.read(cx);
            m.outranks(s.session, &row.role_ids, cx)
        });
        let button = may.then(|| {
            let (me, name) = (cx.weak_entity(), name.clone());
            let selector = format!("unban-{id}");
            let button = Button::new(
                SharedString::from(selector.clone()),
                ButtonKind::Secondary,
                Text::new(Key::MemberUnban),
            )
            .small()
            .loading(self.sending.contains(&id))
            .on_first_click(move |_, cx| {
                let name = name.clone();
                me.update(cx, |this, cx| this.unban(id, name, cx)).ok();
            });
            div()
                .flex_none()
                .debug_selector(move || selector)
                .child(button)
        });
        div()
            .debug_selector(move || format!("banned-{id}"))
            .px(t.space.s4)
            .py(t.space.s1)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .child(
                div()
                    .id(("banned-name", at))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .tooltip(tooltip(name.clone()))
                    .child(name),
            )
            .children(button)
            .into_any_element()
    }
}

impl Render for BannedList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_unix();
        let held: Vec<usize> = (self.rows.iter().enumerate())
            .filter(|(_, r)| r.holds(now))
            .map(|(at, _)| at)
            .collect();
        let root = div().flex_none();
        if held.is_empty() {
            self.drawn.none(&self.scroll, cx);
            return root;
        }
        let border = Theme::of(cx).colors.border;
        let max = px(MAX_HEIGHT);
        let fill = px(LEAST_ROW) * held.len() >= max;
        let keys = || {
            let ids = held.iter().filter_map(|&at| self.rows.get(at));
            ids.map(|r| r.row.id).collect()
        };
        let in_view = (self.drawn).in_view(fill, keys, &self.scroll, window, cx);
        let rows = if let Some(rows) = in_view {
            let me = cx.weak_entity();
            let list = rows.element(move |ix, _, cx| {
                let row = me.update(cx, |this, cx| Some(this.row(*held.get(ix)?, cx)));
                let row = row.ok().flatten();
                div().w_full().children(row).into_any_element()
            });
            div().h(max).child(list.size_full()).into_any_element()
        } else {
            let rows: Vec<_> = held.iter().map(|&at| self.row(at, cx)).collect();
            div()
                .id("banned-rows")
                .max_h(max)
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .children(rows)
                .into_any_element()
        };
        root.child(
            div()
                .debug_selector(|| "banned-members".into())
                .border_t_1()
                .border_color(border)
                .child(section_label(Text::new(Key::MembersBanned).resolve(), cx))
                .child(rows),
        )
    }
}
