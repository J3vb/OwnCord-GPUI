//! Moving channels and categories (UI-111): Move Up and Move Down in a
//! channel's menu, and dragging rows and headers in the sidebar. A channel
//! shows at its new place at once and goes back when the server refuses; a
//! category moves when the server says so.
//!
//! What a drop does is ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/channels/sidebar/dragReorder.ts` and
//! `dragHitTest.ts`.

use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, DragMoveEvent, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{
    CategoryId, ChannelId, ChannelOp, ChannelPlace, ChannelRow, SessionId,
};
use owncord_ui::kit::{IconName, MenuItem};
use owncord_ui::{ChannelIcon, Ground, Key, Text, Theme, Toast, ToastKind};
use owncord_viewmodel::{ChannelGroup, ChannelSpot, GroupKey, Right};

use super::categories::ask_server;
use super::channel_menu::MenuSource;
use super::panels::glyph;
use super::shell::ServerShell;

/// How long a place the server took is still shown without its message.
const CONFIRM_WAIT: Duration = Duration::from_secs(2);
/// The height of a channel's own row, above its people.
const ROW: Pixels = px(36.);

/// What is being dragged, and what follows the pointer.
#[derive(Clone)]
enum DraggedRow {
    Channel {
        id: ChannelId,
        name: SharedString,
        icon: ChannelIcon,
    },
    Category {
        id: CategoryId,
        name: SharedString,
    },
}

/// A row of `session` being dragged.
#[derive(Clone)]
struct Dragged {
    session: SessionId,
    row: DraggedRow,
}

pub(crate) struct DragChip(DraggedRow);

impl Render for DragChip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(cx);
        let (mark, name) = match &self.0 {
            DraggedRow::Channel { name, icon, .. } => (Some(*icon), name.clone()),
            DraggedRow::Category { name, .. } => (None, name.clone()),
        };
        div()
            .debug_selector(|| "channel-drag".into())
            .w(px(170.))
            .px(t.space.s2)
            .py(px(6.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.sm)
            .bg(t.colors.bg_active)
            .border_1()
            .border_color(t.colors.border_strong)
            .shadow_md()
            .text_size(t.text.md)
            .font_weight(FontWeight::BOLD)
            .text_color(t.colors.header_primary)
            .children(mark.map(|m| {
                m.draw(16., &Ground::new(t.colors.bg_active), cx)
                    .text_color(t.colors.text_muted)
            }))
            .child(div().min_w_0().truncate().child(name))
    }
}

/// The row in the air and where it would land.
#[derive(Debug)]
pub(crate) struct InAir {
    row: RowId,
    mark: Option<DropMark>,
    /// What follows the pointer. It is gone when the drag is, which can end
    /// without a word.
    chip: WeakEntity<DragChip>,
}

impl InAir {
    fn flying(&self) -> bool {
        self.chip.upgrade().is_some()
    }

    /// What the rows show of it.
    pub(super) fn shown(&self) -> impl PartialEq + use<> {
        (self.row, self.mark.clone(), self.flying())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowId {
    Channel(ChannelId),
    Category(CategoryId),
}

impl DraggedRow {
    fn id(&self) -> RowId {
        match self {
            Self::Channel { id, .. } => RowId::Channel(*id),
            Self::Category { id, .. } => RowId::Category(*id),
        }
    }
}

/// Where what is being dragged would land.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DropMark {
    /// The group under the pointer, and the row in it.
    spot: ChannelSpot,
    /// Above the row or header, not below it.
    before: bool,
}

impl MenuSource {
    /// Shows `places` and asks the server for them.
    fn move_channels(&self, places: Vec<ChannelPlace>, cx: &mut App) {
        if places.is_empty() {
            return;
        }
        let by = (self.models).update(cx, |m, cx| m.show_moved(self.session, &places, cx));
        let answer =
            (self.chat).manage_channels(self.session, ChannelOp::MoveChannels { places }, cx);
        let (models, session) = (self.models.downgrade(), self.session);
        cx.spawn(async move |cx| {
            let failed = answer.await.is_err();
            if !failed {
                // The message with the new place may still be on its way.
                cx.background_executor().timer(CONFIRM_WAIT).await;
            }
            cx.update(|cx| {
                models.update(cx, |m, cx| m.end_moved(session, by, cx)).ok();
                if failed {
                    Toast::new(ToastKind::Error, Text::new(Key::ChannelMoveFailed)).show(cx);
                }
            });
        })
        .detach();
    }

    fn step(&self, channel: ChannelId, down: bool, cx: &App) -> Option<Vec<ChannelPlace>> {
        let m = self.models.read(cx);
        let hidden = |c| m.left_out(self.session, c, false, cx);
        let pins = m.sidebar_pins.read(cx);
        (m.tree_of(self.session, cx)?).channel_step(channel, down, pins, hidden)
    }

    /// Move Up and Move Down of `channel`; none without the right to manage
    /// channels, and for a pinned row.
    pub(super) fn channel_steps(&self, channel: ChannelId, cx: &App) -> Vec<MenuItem> {
        let m = self.models.read(cx);
        let pins = m.sidebar_pins.read(cx);
        if !m.rights(self.session, cx).has(Right::MANAGE_CHANNELS)
            || pins.is_pinned(self.session, channel)
        {
            return Vec::new();
        }
        let step = |label, icon, down| {
            let none = self.step(channel, down, cx).is_none();
            let source = self.clone();
            MenuItem::new(Text::new(label), move |_, cx| {
                // From the order of this moment, not of the menu's opening.
                let places = source.step(channel, down, cx);
                source.move_channels(places.unwrap_or_default(), cx);
            })
            .icon(icon)
            .disabled(none)
        };
        vec![
            step(Key::ChannelMoveUp, IconName::ArrowUp, false),
            step(Key::ChannelMoveDown, IconName::ArrowDown, true),
        ]
    }
}

impl ServerShell {
    /// Whether the rows of `session` can be dragged.
    fn may_order(&self, session: SessionId, cx: &App) -> bool {
        let m = self.models.read(cx);
        m.rights(session, cx).has(Right::MANAGE_CHANNELS)
    }

    /// The pointer moved with `dragged`: over the element at `bounds`, or
    /// away from it.
    fn drag_over(&mut self, dragged: &Dragged, at: &Place, over: bool, cx: &mut Context<Self>) {
        let mark = over.then(|| self.drop_mark_at(dragged, at, cx)).flatten();
        let Some(air) = self.in_air.as_mut() else {
            return;
        };
        let here = air.mark.as_ref().is_some_and(|m| at.is(m));
        if air.mark != mark && (over || here) {
            air.mark = mark;
            cx.notify();
        }
    }

    /// Where `dragged` would land at `at`; `None` where it cannot.
    fn drop_mark_at(&self, dragged: &Dragged, at: &Place, cx: &App) -> Option<DropMark> {
        let m = self.models.read(cx);
        if m.navigator.read(cx).session() != Some(dragged.session) {
            return None;
        }
        let tree = m.shown_tree().read(cx);
        let spot = ChannelSpot {
            group: at.group.clone(),
            row: at.row.map(|row| (row, at.upper)),
        };
        match &dragged.row {
            DraggedRow::Channel { id, .. } => {
                let places = tree.channel_drop(*id, &spot, m.sidebar_pins.read(cx))?;
                let before = at.row.is_some() && at.upper;
                (!places.is_empty()).then_some(DropMark { spot, before })
            }
            // Over a header's upper half it goes before that category,
            // anywhere else in the group after it.
            DraggedRow::Category { id, .. } => {
                let GroupKey::Category(other) = at.group else {
                    return None;
                };
                let before = at.row.is_none() && at.upper;
                tree.category_drop(*id, other, before)?;
                Some(DropMark { spot, before })
            }
        }
    }

    /// `dragged` was let go on the place last marked.
    fn drop_row(&mut self, dragged: &Dragged, cx: &mut Context<Self>) {
        cx.notify();
        let Some(mark) = self.in_air.take().and_then(|a| a.mark) else {
            return;
        };
        let source = self.menu_source(dragged.session);
        let m = self.models.read(cx);
        let tree = m.shown_tree().read(cx);
        // Another server on screen, or the right lost, since the last move.
        if tree.session() != Some(dragged.session) || !self.may_order(dragged.session, cx) {
            return;
        }
        match (&dragged.row, &mark.spot.group) {
            (DraggedRow::Channel { id, .. }, _) => {
                let places = tree.channel_drop(*id, &mark.spot, m.sidebar_pins.read(cx));
                source.move_channels(places.unwrap_or_default(), cx);
            }
            (DraggedRow::Category { id, .. }, GroupKey::Category(other)) => {
                if let Some(order) = tree.category_drop(*id, *other, mark.before) {
                    let op = ChannelOp::OrderCategories { order };
                    ask_server(&source.chat, dragged.session, op, cx);
                }
            }
            _ => {}
        }
    }
}

/// An element of the sidebar something can be let go on.
#[derive(Clone)]
struct Place {
    group: GroupKey,
    /// The channel of a row; `None` for a header.
    row: Option<ChannelId>,
    /// The pointer is on the upper half of the row itself.
    upper: bool,
}

impl Place {
    fn is(&self, mark: &DropMark) -> bool {
        mark.spot.group == self.group && mark.spot.row.map(|r| r.0) == self.row
    }
}

/// `content` as a place to let rows go on, with the line that shows where
/// they land.
fn target(
    shell: &ServerShell,
    group: &GroupKey,
    row: Option<ChannelId>,
    content: AnyElement,
    me: &WeakEntity<ServerShell>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let place = Place {
        group: group.clone(),
        row,
        upper: false,
    };
    let line = (shell.in_air.as_ref())
        .filter(|a| a.flying())
        .and_then(|a| a.mark.as_ref())
        .filter(|m| place.is(m))
        .map(|m| m.before);
    let id: SharedString = match row {
        Some(row) => format!("drop-channel-{row}").into(),
        None => format!("drop-group-{}", group.id().unwrap_or_default()).into(),
    };
    let (over, drop) = (me.clone(), me.clone());
    div()
        .id(id)
        .relative()
        .on_drag_move::<Dragged>(move |ev: &DragMoveEvent<Dragged>, _, cx| {
            let at = ev.event.position;
            let place = Place {
                upper: at.y < ev.bounds.top() + ev.bounds.size.height.min(ROW) / 2.,
                ..place.clone()
            };
            let inside = ev.bounds.contains(&at);
            let dragged = ev.drag(cx).clone();
            over.update(cx, |s, cx| s.drag_over(&dragged, &place, inside, cx))
                .ok();
        })
        .on_drop(move |dragged: &Dragged, _, cx| {
            drop.update(cx, |s, cx| s.drop_row(dragged, cx)).ok();
        })
        .child(content)
        .when_some(line, |d, before| {
            d.child(
                div()
                    .debug_selector(|| "drop-line".into())
                    .absolute()
                    .left(t.space.s2)
                    .right(t.space.s2)
                    .h(px(2.))
                    .rounded_full()
                    .bg(t.colors.accent)
                    .map(|d| {
                        if before {
                            d.top(px(-1.))
                        } else {
                            d.bottom(px(-1.))
                        }
                    }),
            )
        })
        .into_any_element()
}

/// `content` to drag as `row`, faint while it is in the air.
fn source(
    shell: &ServerShell,
    session: SessionId,
    row: DraggedRow,
    content: AnyElement,
    me: &WeakEntity<ServerShell>,
) -> AnyElement {
    let flying = (shell.in_air.as_ref()).is_some_and(|a| a.row == row.id() && a.flying());
    let id: SharedString = match &row {
        DraggedRow::Channel { id, .. } => format!("drag-channel-{id}").into(),
        DraggedRow::Category { id, .. } => format!("drag-category-{id}").into(),
    };
    let me = me.clone();
    div()
        .id(id)
        .when(flying, |d| d.opacity(0.35))
        .on_drag(Dragged { session, row }, move |dragged, _, _, cx| {
            let chip = cx.new(|_| DragChip(dragged.row.clone()));
            let air = InAir {
                row: dragged.row.id(),
                mark: None,
                chip: chip.downgrade(),
            };
            me.update(cx, |s, cx| {
                s.in_air = Some(air);
                cx.notify();
            })
            .ok();
            chip
        })
        .child(content)
        .into_any_element()
}

/// The row of `ch`, to drag to another place in `session`, whose channels the
/// viewer may order. Not in the pinned group, whose rows have no place of
/// their own.
pub(super) fn drag_channel(
    shell: &ServerShell,
    session: Option<SessionId>,
    group: &GroupKey,
    ch: &ChannelRow,
    row: AnyElement,
    me: &WeakEntity<ServerShell>,
) -> AnyElement {
    let Some(session) = session.filter(|_| *group != GroupKey::Pinned) else {
        return row;
    };
    let name = SharedString::from(ch.name.to_string());
    let dragged = DraggedRow::Channel {
        id: ch.id,
        name,
        icon: glyph(ch),
    };
    source(shell, session, dragged, row, me)
}

/// Everything of channel `ch` (its row, its people, its threads), to let a
/// row go on when the viewer `may_order` the channels.
pub(super) fn drop_on_channel(
    shell: &ServerShell,
    may_order: bool,
    group: &GroupKey,
    ch: ChannelId,
    content: AnyElement,
    me: &WeakEntity<ServerShell>,
    cx: &App,
) -> AnyElement {
    if may_order {
        target(shell, group, Some(ch), content, me, cx)
    } else {
        content
    }
}

/// The header of `group` with `below`, the line of an empty category: in the
/// `session` whose channels the viewer may order, rows can be let go on both,
/// and a category can be dragged by its header.
pub(super) fn header(
    shell: &ServerShell,
    session: Option<SessionId>,
    group: &ChannelGroup,
    content: AnyElement,
    below: Option<AnyElement>,
    me: &WeakEntity<ServerShell>,
    cx: &App,
) -> AnyElement {
    let Some(session) = session else {
        return div().child(content).children(below).into_any_element();
    };
    let content = match (&group.key, &group.name) {
        (GroupKey::Category(id), Some(name)) => {
            let name = SharedString::from(name.to_string());
            let row = DraggedRow::Category { id: *id, name };
            source(shell, session, row, content, me)
        }
        _ => content,
    };
    let all = div().child(content).children(below).into_any_element();
    target(shell, &group.key, None, all, me, cx)
}
