//! What a voice channel's row says besides its name (UI-65): how long
//! somebody has been in it, how full it is, its status line, and the AFK
//! channel's marks. The people in it can be dragged to another voice
//! channel by those who may move them.
//!
//! The behaviour follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/channels/voiceStatusLine.ts` and
//! `Client/src/features/voice/dragMove.ts`.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{CallAction, ChannelId, ChannelRow, SessionId, UserId};
use owncord_services::{Spot, member_picture};
use owncord_ui::Avatar;
use owncord_ui::AvatarPicture;
use owncord_ui::components::ChannelRowView;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{FieldEvent, Key, Text, TextField, Theme, streamer};
use owncord_viewmodel::{
    ConnectionBadge, VoiceChannelInfo, call_channel, can_drag, now_unix_ms, session_timer,
    voice_channel_info,
};

use super::shell::ServerShell;
use super::status_menu::{CUSTOM_STATUS_MAX, custom_status_text, one_line};
use super::voice_person;

pub(super) mod each_second;
pub(super) mod status_key;

/// The green time on a voice channel's row, its own view: it draws itself
/// again each second, all of them on the same one.
pub(crate) struct RoomTimer {
    started_at_ms: i64,
    tick: Option<Task<()>>,
}

impl RoomTimer {
    fn new(started_at_ms: i64) -> Self {
        Self {
            started_at_ms,
            tick: None,
        }
    }
}

impl Render for RoomTimer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_unix_ms();
        self.tick = Some(each_second::next(now, cx));
        let t = Theme::of(cx);
        let green = t.colors.green;
        div()
            .id("voice-room-timer")
            .debug_selector(|| "voice-room-timer".into())
            .tooltip(tooltip(Text::new(Key::RoomTimerTip).resolve()))
            .flex_none()
            .px(px(7.))
            .py(px(1.))
            .rounded_full()
            .bg(gpui::Hsla { a: 0.18, ..green })
            .text_size(t.text.xs)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(t.colors.text_positive)
            .child(session_timer(
                self.started_at_ms,
                now - now.rem_euclid(1000),
            ))
    }
}

/// The status line being written.
pub(crate) struct EditingStatus {
    pub(super) session: SessionId,
    pub(super) channel: ChannelId,
    field: TextField,
    _subscriptions: [Subscription; 2],
}

impl EditingStatus {
    /// Whether the text is longer than a status can be.
    pub(super) fn too_long(&self, cx: &App) -> bool {
        one_line(&self.field.value(cx)).chars().count() > CUSTOM_STATUS_MAX
    }
}

/// The voice rows' state in the shell.
#[derive(Default)]
pub(crate) struct Rooms {
    pub(super) timers: HashMap<ChannelId, Entity<RoomTimer>>,
    pub(super) editing: Option<EditingStatus>,
    /// The call's place as last drawn.
    pub(super) call: Option<(SessionId, ChannelId)>,
}

impl Rooms {
    /// Whether an input method is composing in the status field.
    pub(crate) fn composing(&self, cx: &App) -> bool {
        (self.editing.as_ref()).is_some_and(|e| e.field.is_composing(cx))
    }
}

/// Somebody on their way to another voice channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dragged {
    session: SessionId,
    from: ChannelId,
    user: UserId,
}

/// What follows the pointer.
struct DragChip {
    name: SharedString,
    picture: Option<AvatarPicture>,
}

impl Render for DragChip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(cx);
        div()
            .debug_selector(|| "voice-drag".into())
            .px(t.space.s2)
            .py(px(3.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.sm)
            .bg(t.colors.bg_active)
            .border_1()
            .border_color(t.colors.border_strong)
            .shadow_md()
            .text_size(t.text.md)
            .text_color(t.colors.text_normal)
            .child(Avatar::new(self.name.clone(), px(24.)).picture(self.picture.clone()))
            .child(self.name.clone())
    }
}

impl ServerShell {
    fn live(&self, session: SessionId, cx: &App) -> bool {
        let servers = self.models.read(cx).servers.read(cx);
        (servers.entry(session)).is_some_and(|e| e.badge == ConnectionBadge::Connected)
    }

    fn room_info(&self, session: SessionId, row: &ChannelRow, cx: &App) -> VoiceChannelInfo {
        let m = self.models.read(cx);
        let in_it = call_channel(m.voice.read(cx).status()) == Some((session, row.id));
        voice_channel_info(m.shown_tree().read(cx), row, in_it, self.live(session, cx))
    }

    /// Follows the tree and the call: a timer for each room that has one,
    /// and an open status field closes once the user left the channel.
    pub(crate) fn sync_rooms(&mut self, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let tree = m.shown_tree().read(cx);
        let started: Vec<(ChannelId, i64)> = (tree.groups().iter())
            .flat_map(|g| &g.channels)
            .filter(|c| !tree.voice_participants(c.id).is_empty())
            .filter_map(|c| Some((c.id, tree.voice_room(c.id)?.started_at_ms?)))
            .collect();
        let editable = self.rooms.editing.as_ref().is_some_and(|e| {
            tree.session() == Some(e.session)
                && (tree.channel(e.channel))
                    .is_some_and(|row| self.room_info(e.session, row, cx).can_set_status)
        });
        self.rooms.call = call_channel(m.voice.read(cx).status());
        if !editable {
            self.rooms.editing = None;
        }
        (self.rooms.timers).retain(|id, _| started.iter().any(|(c, _)| c == id));
        for (channel, at) in started {
            let timer = (self.rooms.timers.entry(channel))
                .or_insert_with(|| cx.new(|_| RoomTimer::new(at)))
                .clone();
            timer.update(cx, |t, cx| {
                if t.started_at_ms != at {
                    t.started_at_ms = at;
                    cx.notify();
                }
            });
        }
    }

    /// The call moved: the row of its channel is marked.
    pub(crate) fn room_of_call_changed(&mut self, cx: &mut Context<Self>) {
        let now = call_channel(self.models.read(cx).voice.read(cx).status());
        if now != self.rooms.call {
            self.sync_rooms(cx);
            cx.notify();
        }
    }

    fn edit_room_status(
        &mut self,
        session: SessionId,
        channel: ChannelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = self.models.read(cx);
        let Some(row) = m.shown_tree().read(cx).channel(channel).cloned() else {
            return;
        };
        let info = self.room_info(session, &row, cx);
        if !info.can_set_status {
            return;
        }
        let field = TextField::new(Text::new(Key::RoomStatusPlaceholder), false, window, cx);
        field.set_value(info.status.to_string(), window, cx);
        field.focus(window, cx);
        let submit = field.subscribe(window, cx, |this: &mut Self, ev, window, cx| match ev {
            FieldEvent::Submit => this.commit_room_status(window, cx),
            FieldEvent::Changed => cx.notify(),
        });
        let blur = field.on_blur(window, cx, |this: &mut Self, _, cx| {
            this.rooms.editing = None;
            cx.notify();
        });
        self.rooms.editing = Some(EditingStatus {
            session,
            channel,
            field,
            _subscriptions: [submit, blur],
        });
        cx.notify();
    }

    fn commit_room_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.rooms.editing.take_if(|e| !e.too_long(cx)) else {
            return;
        };
        let status = custom_status_text(&e.field.value(cx));
        let row = self
            .models
            .read(cx)
            .shown_tree()
            .read(cx)
            .channel(e.channel);
        let info = row.map(|row| self.room_info(e.session, row, cx));
        if info.is_some_and(|i| i.can_set_status && *i.status != *status) {
            let channel = e.channel;
            self.chat
                .voice_action(e.session, CallAction::Status { channel, status }, cx);
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Escape in the status field; false when none is open.
    pub(crate) fn cancel_room_status(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.rooms.editing.take().is_none() {
            return false;
        }
        self.focus_composer(window, cx);
        cx.notify();
        true
    }

    fn drop_on_room(&mut self, dragged: Dragged, to: ChannelId, cx: &mut Context<Self>) {
        let Dragged {
            session,
            from,
            user,
        } = dragged;
        if from == to || !self.may_drag(dragged, cx) {
            return;
        }
        let action = CallAction::Move { user, to };
        self.chat.voice_action(session, action, cx);
    }

    fn may_drag(&self, d: Dragged, cx: &App) -> bool {
        let m = self.models.read(cx);
        let tree = m.shown_tree().read(cx);
        let me = (m.servers.read(cx).entry(d.session)).and_then(|e| e.user);
        tree.session() == Some(d.session)
            && can_drag(tree, d.from, d.user, me, self.live(d.session, cx))
    }
}

/// Adds the marks of voice channel `row` to its `view`.
pub(super) fn row_marks(
    shell: &ServerShell,
    session: Option<SessionId>,
    row: &ChannelRow,
    view: ChannelRowView,
    cx: &App,
) -> ChannelRowView {
    let Some(session) = session else {
        return view;
    };
    let info = shell.room_info(session, row, cx);
    let t = Theme::of(cx);
    let muted = t.colors.text_muted;
    let mut view = view.in_call(shell.rooms.call == Some((session, row.id)));
    if let Some((people, most)) = info.people {
        view = view.trailing(
            div()
                .id(("voice-room-count", row.id.get().unsigned_abs()))
                .debug_selector(|| "voice-room-count".into())
                .flex_none()
                .text_size(t.text.sm)
                .font_weight(gpui::FontWeight::NORMAL)
                .text_color(muted)
                .tooltip(tooltip(
                    Text::new(Key::RoomCountTip)
                        .arg("connected", people.to_string())
                        .arg("max", most.to_string())
                        .resolve(),
                ))
                .child(format!("{people}/{most}"))
                .into_any_element(),
        );
    }
    if let Some(timer) = shell.rooms.timers.get(&row.id) {
        view = view.trailing(timer.clone().into_any_element());
    }
    if row.voice.locked {
        view = view.after_name(voice_person::lock(row.id, cx));
    }
    if row.voice.join_to_create || row.voice.temporary {
        view = room_mark(row.voice.join_to_create, view, cx);
    }
    if info.afk {
        view = view.hint(Text::new(Key::RoomAfkHint).resolve()).trailing(
            icon(IconName::MicOff)
                .size(px(14.))
                .text_color(muted)
                .into_any_element(),
        );
    }
    // Last: why it cannot be joined is the row's own hover text.
    match super::voice_gate::join_lock(shell.models.read(cx), session, row.id, cx) {
        Some(why) => view.muted(true).hint(why.resolve()),
        None => view,
    }
}

/// "Create" on a channel that makes a room for whoever joins, or "Temp" on
/// such a room (UI-114).
fn room_mark(makes_rooms: bool, view: ChannelRowView, cx: &App) -> ChannelRowView {
    let t = Theme::of(cx);
    let (color, mark, hint) = if makes_rooms {
        let green = t.colors.text_positive;
        (green, Key::RoomCreateMark, Key::RoomCreateHint)
    } else {
        let muted = t.colors.text_muted;
        (muted, Key::RoomTempMark, Key::RoomTempHint)
    };
    let mark = div()
        .debug_selector(move || match makes_rooms {
            true => "room-create-mark".into(),
            false => "room-temp-mark".into(),
        })
        .flex_none()
        .px(px(7.))
        .border_1()
        .border_color(color)
        .rounded_full()
        .text_size(t.text.xs)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(color)
        .child(Text::new(mark).resolve());
    view.hint(Text::new(hint).resolve())
        .trailing(mark.into_any_element())
}

/// The status line in row `ix`, under voice channel `row`, or what offers to
/// write one.
pub(super) fn status_line(
    shell: &ServerShell,
    ix: usize,
    session: Option<SessionId>,
    row: &ChannelRow,
    me: &WeakEntity<ServerShell>,
    cx: &App,
) -> Option<AnyElement> {
    let session = session?;
    let channel = row.id;
    let info = shell.room_info(session, row, cx);
    let t = *Theme::of(cx);
    let c = t.colors;
    let quote = |bar| {
        div()
            .ml(px(36.))
            .mr(t.space.s2)
            .my(px(2.))
            .px(t.space.s2)
            .border_l_2()
            .border_color(bar)
            .rounded_r(t.radius.sm)
            .bg(c.bg_tertiary)
            .text_size(t.text.sm)
    };
    if let Some(e) = (shell.rooms.editing.as_ref())
        .filter(|e| e.channel == channel && e.session == session && info.can_set_status)
    {
        return Some(
            div()
                .debug_selector(|| "voice-room-editor".into())
                .child(quote(c.accent).child(e.field.render_plain("voice-room-status".into())))
                .child(
                    div()
                        .ml(px(36.))
                        .mr(t.space.s2)
                        .pb(px(3.))
                        .text_size(t.text.xs)
                        .map(|d| {
                            if e.too_long(cx) {
                                let most = CUSTOM_STATUS_MAX.to_string();
                                let text = Text::new(Key::StatusTooLong).arg("max", most);
                                d.debug_selector(|| "voice-room-status-long".into())
                                    .text_color(c.text_danger)
                                    .child(text.resolve())
                            } else {
                                d.text_color(c.text_muted)
                                    .child(Text::new(Key::RoomStatusHint).resolve())
                            }
                        }),
                )
                .into_any_element(),
        );
    }
    let empty = info.status.is_empty();
    if empty && !info.can_set_status {
        return None;
    }
    let (text, tip) = if empty {
        (
            Text::new(Key::RoomStatusSet).resolve(),
            Text::new(Key::RoomStatusSetTip).resolve(),
        )
    } else {
        let text = streamer::line(&info.status, cx).0;
        let by = info.status_by.and_then(|u| name_of(shell, session, u, cx));
        let tip = match by {
            Some(name) => Text::new(Key::RoomStatusBy)
                .arg("text", text.to_string())
                .arg("name", name)
                .resolve(),
            None => text.clone(),
        };
        (text, tip)
    };
    let line = quote(if empty { c.border_strong } else { c.accent })
        .id(status_key::id(channel))
        .debug_selector(move || format!("voice-room-status-{}", channel.get()))
        .py(px(3.))
        .text_color(if empty { c.text_muted } else { c.text_normal })
        .truncate()
        .tooltip(tooltip(tip))
        .when(info.can_set_status, |d| {
            let me = me.clone();
            let keys = &shell.channel_rows.keys;
            (keys.drawn_row(ix, status_key::id(channel), cx).on(d, cx))
                .cursor_pointer()
                .hover(move |s| s.bg(c.bg_hover))
                .on_click(move |_, window, cx| {
                    me.update(cx, |this, cx| {
                        this.edit_room_status(session, channel, window, cx);
                    })
                    .ok();
                })
        })
        .child(text);
    Some(line.into_any_element())
}

fn name_of(shell: &ServerShell, session: SessionId, user: UserId, cx: &App) -> Option<String> {
    let members = shell.models.read(cx).shown_members().read(cx);
    let member = members.member(user)?;
    let known = members.session() == Some(session) && !member.name.is_empty();
    known.then(|| member.name.to_string())
}

/// `row` of somebody in voice channel `from`, to drag when they may be.
pub(super) fn draggable(
    shell: &ServerShell,
    session: Option<SessionId>,
    from: ChannelId,
    user: UserId,
    name: SharedString,
    row: AnyElement,
    cx: &App,
) -> AnyElement {
    let dragged = session.map(|session| Dragged {
        session,
        from,
        user,
    });
    let Some(dragged) = dragged.filter(|d| shell.may_drag(*d, cx)) else {
        return row;
    };
    let picture = member_picture(
        shell.models.read(cx),
        dragged.session,
        user,
        Spot("voice-drag", 0),
        cx,
    );
    div()
        .id(("voice-person", user.get().unsigned_abs()))
        .debug_selector(move || format!("voice-person-{}", user.get()))
        .on_drag(dragged, move |_, _, _, cx| {
            let (name, picture) = (name.clone(), picture.clone());
            cx.new(|_| DragChip { name, picture })
        })
        .child(row)
        .into_any_element()
}

/// Voice channel `to` with everything under it: somebody dragged can be
/// dropped anywhere on it.
pub(super) fn room(
    to: ChannelId,
    parts: Vec<AnyElement>,
    me: WeakEntity<ServerShell>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let (over, radius) = (t.colors.modifier_selected, t.radius.sm);
    div()
        .id(("voice-room", to.get().unsigned_abs()))
        .debug_selector(move || format!("voice-room-{}", to.get()))
        .can_drop(move |d, _, _| d.downcast_ref::<Dragged>().is_some_and(|d| d.from != to))
        .drag_over::<Dragged>(move |s, _, _, _| s.bg(over).rounded(radius))
        .on_drop(move |d: &Dragged, _, cx| {
            me.update(cx, |this, cx| this.drop_on_room(*d, to, cx)).ok();
        })
        .children(parts)
        .into_any_element()
}
