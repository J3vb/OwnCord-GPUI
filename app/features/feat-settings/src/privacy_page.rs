//! The Privacy & safety page: the DM switches and the blocked users of the
//! session on screen, as [`PrivacyState`] holds them.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use owncord_client::PrivacyError;
use owncord_client::types::{SessionId, UserId};
use owncord_services::{Spot, member_picture};
use owncord_ui::Avatar;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};
use owncord_viewmodel::ViewModels;

use crate::SettingsActions;
use crate::controls::{SetSwitch, on_off};
use crate::pages::{row, section};
use crate::privacy::{self, DmSwitch, Load, PrivacyState};
use crate::search::marked;

/// The page's own state.
pub(crate) struct PrivacyPage {
    models: Entity<ViewModels>,
    actions: Rc<dyn SettingsActions>,
    state: PrivacyState,
    /// Counts loads, so a late reply from an earlier one is dropped.
    generation: u64,
    /// The On and Off segments of the two DM switches.
    switch_focus: [[FocusHandle; 2]; 2],
    /// Each blocked user's Unblock button.
    block_focus: HashMap<UserId, FocusHandle>,
}

impl PrivacyPage {
    pub(crate) fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn SettingsActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            models,
            actions,
            state: PrivacyState::default(),
            generation: 0,
            switch_focus: std::array::from_fn(|_| {
                std::array::from_fn(|_| cx.focus_handle().tab_stop(true))
            }),
            block_focus: HashMap::new(),
        }
    }

    /// What the page holds.
    pub(crate) fn state(&self) -> &PrivacyState {
        &self.state
    }

    /// The page shows for `session`: asks the server when there is nothing
    /// for that session yet.
    pub(crate) fn show(&mut self, session: SessionId, cx: &mut Context<Self>) {
        if self.state.session == Some(session) {
            return;
        }
        self.generation += 1;
        self.state = PrivacyState::loading(session, self.generation);
        self.fetch_dm(session, cx);
        self.fetch_blocks(session, cx);
    }

    /// The window closed: asked again on the next visit, as another device
    /// may have changed it.
    pub(crate) fn forget(&mut self) {
        self.generation += 1;
        self.state = PrivacyState::default();
    }

    /// The page's sections.
    pub(crate) fn sections(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.dm_section(window, cx)
            .into_iter()
            .chain(self.blocks_section(cx))
            .collect()
    }

    fn fetch_dm(&mut self, session: SessionId, cx: &mut Context<Self>) {
        self.state.dm = Load::Loading;
        let task = self.actions.dm_privacy(session, cx);
        let generation = self.state.generation;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.state.owns(session, generation) {
                    this.state.dm = privacy::loaded(result);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn fetch_blocks(&mut self, session: SessionId, cx: &mut Context<Self>) {
        self.state.blocks = Load::Loading;
        let task = self.actions.blocked_users(session, cx);
        let generation = self.state.generation;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.state.owns(session, generation) {
                    this.state.blocks = privacy::loaded(result);
                    this.ensure_block_focus(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn ensure_block_focus(&mut self, cx: &mut Context<Self>) {
        if let Load::Ready(users) = &self.state.blocks {
            for user in users {
                self.block_focus
                    .entry(*user)
                    .or_insert_with(|| cx.focus_handle().tab_stop(true));
            }
        }
    }

    /// Changes one DM switch: the server's answer becomes the shown value;
    /// a refusal leaves the last confirmed one and says why.
    pub(crate) fn set_dm_switch(&mut self, which: DmSwitch, on: bool, cx: &mut Context<Self>) {
        let (Some(session), Load::Ready(current)) = (self.state.session, &self.state.dm) else {
            return;
        };
        if self.state.saving {
            return;
        }
        let next = PrivacyState::with_switch(*current, which, on);
        if next == *current {
            return;
        }
        self.state.saving = true;
        self.state.dm_problem = None;
        cx.notify();
        let task = self.actions.set_dm_privacy(session, next, cx);
        let generation = self.state.generation;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if !this.state.owns(session, generation) {
                    return;
                }
                this.state.saving = false;
                match result {
                    Ok(stored) => this.state.dm = Load::Ready(stored),
                    Err(e) => {
                        this.state.dm_problem = Some(privacy::change_problem(&e));
                        // What the server holds now decides what is shown.
                        if e == PrivacyError::Unconfirmed {
                            this.fetch_dm(session, cx);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Unblocks `user`; the row goes once the server agrees.
    pub(crate) fn unblock(&mut self, user: UserId, cx: &mut Context<Self>) {
        let Some(session) = self.state.session else {
            return;
        };
        if self.state.unblocking.contains(&user) {
            return;
        }
        self.state.unblocking.push(user);
        self.state.blocks_problem = None;
        cx.notify();
        let task = self.actions.unblock(session, user, cx);
        let generation = self.state.generation;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if !this.state.owns(session, generation) {
                    return;
                }
                this.state.unblocking.retain(|u| *u != user);
                match result {
                    Ok(()) => {
                        if let Load::Ready(users) = &mut this.state.blocks {
                            users.retain(|u| *u != user);
                        }
                    }
                    Err(e) => {
                        this.state.blocks_problem = Some(privacy::change_problem(&e));
                        if e == PrivacyError::Unconfirmed {
                            this.fetch_blocks(session, cx);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn status_line(key: Key, color: gpui::Hsla, cx: &App) -> AnyElement {
        div()
            .py(px(6.))
            .text_size(Theme::of(cx).text.sm)
            .text_color(color)
            .child(Text::new(key).resolve())
            .into_any_element()
    }

    fn retry(
        id: &'static str,
        cx: &mut Context<Self>,
        again: fn(&mut Self, SessionId, &mut Context<Self>),
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        div()
            .debug_selector(move || id.into())
            .child(
                Button::new(id, ButtonKind::Secondary, Text::new(Key::PrivacyRetry)).on_click(
                    move |_, cx| {
                        me.update(cx, |this, cx| {
                            if let Some(s) = this.state.session {
                                again(this, s, cx);
                                cx.notify();
                            }
                        })
                        .ok();
                    },
                ),
            )
            .into_any_element()
    }

    fn dm_section(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = Theme::of(cx).colors;
        let rows: Vec<AnyElement> = match &self.state.dm {
            Load::Unavailable => return None,
            Load::Idle | Load::Loading => {
                vec![Self::status_line(Key::PrivacyDmLoading, c.text_muted, cx)]
            }
            Load::Failed => vec![
                Self::status_line(Key::PrivacyDmLoadFailed, c.text_danger, cx),
                Self::retry("settings-dm-retry", cx, Self::fetch_dm),
            ],
            Load::Ready(v) => {
                let v = *v;
                let enabled = !self.state.saving;
                let allow: SetSwitch<Self> =
                    Rc::new(|this, on, cx| this.set_dm_switch(DmSwitch::AllowMemberDms, on, cx));
                let requests: SetSwitch<Self> =
                    Rc::new(|this, on, cx| this.set_dm_switch(DmSwitch::MessageRequests, on, cx));
                let allow = on_off(
                    "allow-member-dms",
                    &self.switch_focus[0],
                    v.allow_member_dms,
                    enabled,
                    allow,
                    window,
                    cx,
                );
                let requests_desc = if v.allow_member_dms {
                    Key::PrivacyRequestsDesc
                } else {
                    Key::PrivacyRequestsDisabled
                };
                let requests = on_off(
                    "message-requests",
                    &self.switch_focus[1],
                    v.message_requests,
                    enabled && v.allow_member_dms,
                    requests,
                    window,
                    cx,
                );
                let mut rows = vec![
                    row(
                        Key::PrivacyAllowDms,
                        Some(Text::new(Key::PrivacyAllowDmsDesc).resolve()),
                        allow,
                        cx,
                    ),
                    row(
                        Key::PrivacyRequests,
                        Some(Text::new(requests_desc).resolve()),
                        requests,
                        cx,
                    ),
                ];
                if let Some(k) = self.state.dm_problem {
                    rows.push(Self::status_line(k, c.text_danger, cx));
                }
                rows
            }
        };
        Some(section(Key::PrivacyDmHeading, rows, cx))
    }

    /// The name of `user` and, when a nickname hides it, "@username". Who
    /// left the server may still be in a direct message.
    fn blocked_name(&self, user: UserId, cx: &App) -> (SharedString, Option<SharedString>) {
        let m = self.models.read(cx);
        let members = m.shown_members().read(cx);
        let called = |name: &str, username: &str| {
            let handle = (username != name).then(|| SharedString::from(format!("@{username}")));
            (SharedString::from(name.to_owned()), handle)
        };
        let member = members
            .member(user)
            .filter(|_| members.session() == self.state.session);
        if let Some(x) = member {
            return called(&x.row.name, &x.row.username);
        }
        let direct = m.direct.read(cx);
        match self.state.session.and_then(|s| direct.person(s, user)) {
            Some(p) if p.display_name.trim().is_empty() => called(&p.username, &p.username),
            Some(p) => called(&p.display_name, &p.username),
            None => (Text::new(Key::PrivacyUnknownUser).resolve(), None),
        }
    }

    /// The blocked users as listed: name and "@username" (tests).
    pub(crate) fn blocked_names(&self, cx: &App) -> Vec<(SharedString, Option<SharedString>)> {
        match &self.state.blocks {
            Load::Ready(users) => users.iter().map(|u| self.blocked_name(*u, cx)).collect(),
            _ => Vec::new(),
        }
    }

    fn blocks_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let rows: Vec<AnyElement> = match &self.state.blocks {
            Load::Unavailable => return None,
            Load::Idle | Load::Loading => vec![Self::status_line(
                Key::PrivacyBlockedLoading,
                c.text_muted,
                cx,
            )],
            Load::Failed => vec![
                Self::status_line(Key::PrivacyBlockedLoadFailed, c.text_danger, cx),
                Self::retry("settings-blocked-retry", cx, Self::fetch_blocks),
            ],
            Load::Ready(users) if users.is_empty() => {
                vec![Self::status_line(
                    Key::PrivacyBlockedEmpty,
                    c.text_muted,
                    cx,
                )]
            }
            Load::Ready(users) => {
                let mut rows: Vec<AnyElement> = users
                    .iter()
                    .map(|&user| {
                        let (name, handle) = self.blocked_name(user, cx);
                        let busy = self.state.unblocking.contains(&user);
                        let me = cx.entity().downgrade();
                        let id = SharedString::from(format!("settings-unblock-{}", user.get()));
                        let sel = id.to_string();
                        let mut button = Button::new(
                            id.clone(),
                            ButtonKind::Secondary,
                            Text::new(Key::PrivacyUnblock),
                        )
                        .loading(busy)
                        .disabled(busy)
                        .on_first_click(move |_, cx| {
                            me.update(cx, |this, cx| this.unblock(user, cx)).ok();
                        });
                        if let Some(h) = self.block_focus.get(&user) {
                            button = button.track_focus(h);
                        }
                        div()
                            .min_h(px(42.))
                            .py(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(Avatar::new(name.clone(), px(28.)).picture(
                                self.state.session.and_then(|session| {
                                    let spot = Spot("blocked", user.get());
                                    member_picture(self.models.read(cx), session, user, spot, cx)
                                }),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(c.text_normal)
                                            .child(UserText::new(name).0),
                                    )
                                    .children(handle.map(|h| {
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(t.text.xs)
                                            .text_color(c.text_muted)
                                            .child(UserText::new(h).0)
                                    })),
                            )
                            .child(div().debug_selector(move || sel.clone()).child(button))
                            .into_any_element()
                    })
                    .collect();
                if let Some(k) = self.state.blocks_problem {
                    rows.push(Self::status_line(k, c.text_danger, cx));
                }
                rows
            }
        };
        let mut all = vec![
            div()
                .py(px(6.))
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(marked(Text::new(Key::PrivacyBlockedDesc).resolve(), cx))
                .into_any_element(),
        ];
        all.extend(rows);
        Some(section(Key::PrivacyBlockedHeading, all, cx))
    }
}
