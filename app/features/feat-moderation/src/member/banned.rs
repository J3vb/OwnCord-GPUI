//! The banned members of the server on screen, under its member list, for
//! who may ban: they left the list, so there is no other place to undo it.
//! Ported from J3vb/OwnCord `Client/src/features/members/memberPanel.ts`
//! (AGPL-3.0).

use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use owncord_client::member_actions::BannedMember;
use owncord_client::moderation::ModerationError;
use owncord_client::types::{SessionId, UserId};
use owncord_ui::components::section_label;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};
use owncord_viewmodel::{Right, ViewModels, now_unix, parse_rfc3339};

use crate::MemberActions;
use crate::actions::ask;
use crate::member::{Member, unban};

/// Past this height the list scrolls: the members keep most of the column.
const MAX_HEIGHT: f32 = 200.;

/// What the list was read for. Somebody banned leaves the members and
/// somebody unbanned comes back, so another count or sum means another ban
/// may be in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    session: SessionId,
    members: usize,
    sum: i64,
}

/// The section. It draws nothing while nobody is banned.
pub struct BannedList {
    models: Entity<ViewModels>,
    actions: Rc<dyn MemberActions>,
    seen: Option<Seen>,
    /// Counts the reads: only the last one's answer counts.
    asked: u64,
    /// A read is on its way; a change meanwhile asks once more after it.
    reading: bool,
    again: bool,
    rows: Vec<BannedMember>,
    sending: HashSet<UserId>,
    _changes: [Subscription; 3],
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
        let mut this = Self {
            _changes: [
                cx.observe(&models, |this, _, cx| this.look(cx)),
                cx.observe(&members, |this, _, cx| this.look(cx)),
                cx.observe(&navigator, |this, _, cx| this.look(cx)),
            ],
            models,
            actions,
            seen: None,
            asked: 0,
            reading: false,
            again: false,
            rows: Vec::new(),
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

    fn look(&mut self, cx: &mut Context<Self>) {
        let now = self.wanted(cx);
        if now == self.seen {
            return;
        }
        let before = std::mem::replace(&mut self.seen, now);
        if before.map(|s| s.session) != now.map(|s| s.session) {
            self.rows.clear();
            self.sending.clear();
            self.asked += 1;
            self.reading = false;
            cx.notify();
        }
        self.read(cx);
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.seen.map(|s| s.session) else {
            return;
        };
        if self.reading {
            self.again = true;
            return;
        }
        let Some(api) = self.actions.members(session, cx) else {
            return;
        };
        self.asked += 1;
        self.reading = true;
        self.again = false;
        let asked = self.asked;
        let answer = ask(&*self.actions, async move { api.banned().await }, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| this.land(asked, answer, cx))
                .ok();
        })
        .detach();
    }

    /// A read that failed keeps what was there: the next change asks again.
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
        if let Ok(rows) = answer {
            self.rows = rows;
        }
        cx.notify();
        if self.again {
            self.read(cx);
        }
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
                        this.rows.retain(|r| r.id != user);
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn row(&self, row: &BannedMember, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let id = row.id;
        let name = UserText::new(row.shown_name().to_owned()).0;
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
            .on_click(move |_, cx| {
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
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(name),
            )
            .children(button)
            .into_any_element()
    }
}

/// Whether the ban of `row` still holds at `now` (Unix seconds): the server
/// keeps listing one that ran out. A time this build cannot read holds.
fn in_force(row: &BannedMember, now: i64) -> bool {
    let end = row.ban_expires.as_ref();
    end.and_then(|t| parse_rfc3339(&t.0))
        .is_none_or(|end| end > now)
}

impl Render for BannedList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_unix();
        let held: Vec<BannedMember> = (self.rows.iter())
            .filter(|r| in_force(r, now))
            .cloned()
            .collect();
        let rows: Vec<AnyElement> = held.iter().map(|r| self.row(r, cx)).collect();
        let border = Theme::of(cx).colors.border;
        let head =
            (!rows.is_empty()).then(|| section_label(Text::new(Key::MembersBanned).resolve(), cx));
        div().flex_none().children(head.map(|head| {
            div()
                .debug_selector(|| "banned-members".into())
                .border_t_1()
                .border_color(border)
                .child(head)
                .child(
                    div()
                        .id("banned-rows")
                        .max_h(px(MAX_HEIGHT))
                        .overflow_y_scroll()
                        .children(rows),
                )
        }))
    }
}
