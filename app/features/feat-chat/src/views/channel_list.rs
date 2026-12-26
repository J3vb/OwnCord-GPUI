//! The channel list of the sidebar: which rows stand in it, in order, and
//! each of them built while it is in view. A large server has hundreds, and
//! the sidebar is drawn again for every change it may show.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, ElementId, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, SharedString, Styled as _, WeakEntity, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, ChannelKind, ChannelRow, SessionId, UserId};
use owncord_services::{Person, Spot, member_picture, opens_profile};
use owncord_ui::components::{ChannelRowView, ParticipantMark, VoiceParticipantRow};
use owncord_ui::kit::IconName;
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::{Key, RowFocus, Text, Theme, UserText, VirtualRows};
use owncord_viewmodel::{ChannelGroup, FoldedRow, GroupKey, Right, VoiceParticipant};

use super::identity::{not_decrypted_mark, shield_mark};
use super::panels::{category_key, category_row, empty_category, glyph, silence_mark};
use super::shell::ServerShell;
use super::{channel_moves, followed_threads, voice_person, voice_rooms};
use row_menu::with_menu;

mod places;
mod row_menu;

/// The list's rows in the shell.
pub(crate) struct ChannelList {
    /// The keyboard on them.
    pub(super) keys: RowFocus,
    rows: VirtualRows<RowId>,
    /// How many each had at the last draw: rows for the keyboard, lines of a
    /// voice channel's status, and people in it who play or listen to
    /// something.
    lines: RefCell<Vec<(usize, usize, usize)>>,
    places: places::Places,
}

/// What makes a row the same one: a group's header, or a channel in it with
/// its threads or people. A pinned channel stands in one group only.
#[derive(PartialEq, Eq, Hash)]
struct RowId {
    session: Option<SessionId>,
    group: GroupKey,
    channel: Option<ChannelId>,
}

/// What a draw of the list shows, worked out once for all its rows.
pub(super) struct Plan {
    session: Option<SessionId>,
    groups: Vec<ChannelGroup>,
    rows: Vec<PlannedRow>,
    open: Option<ChannelId>,
    viewer: Option<UserId>,
    may_pin: bool,
    /// The viewer may manage the channels: they can be dragged.
    pub(super) manages: bool,
}

/// A row and its place in [`Plan::groups`].
struct PlannedRow {
    group: usize,
    /// The group is folded.
    folded: bool,
    /// `None` for the group's header.
    channel: Option<PlannedChannel>,
}

struct PlannedChannel {
    row: Arc<ChannelRow>,
    unread: bool,
    mentions: u32,
    muted: bool,
}

impl PlannedChannel {
    fn is_text(&self) -> bool {
        self.row.kind != ChannelKind::Voice
    }
}

impl Plan {
    /// The list of the server on screen, with `open` as its open channel.
    pub(super) fn new(shell: &ServerShell, open: Option<ChannelId>, cx: &App) -> Self {
        let m = shell.models.read(cx);
        let session = m.shown_tree().read(cx).session();
        let pins = m.sidebar_pins.read(cx);
        let mut plan = Self {
            session,
            groups: session.map_or_else(Vec::new, |s| m.sidebar_groups(s, cx)),
            rows: Vec::new(),
            open,
            viewer: shell.own_presence(cx).user,
            may_pin: session.is_some_and(|s| pins.supported(s)),
            manages: session.is_some_and(|s| m.rights(s, cx).has(Right::MANAGE_CHANNELS)),
        };
        let server = session.and_then(|s| m.server_key(s, cx));
        let mut rows = Vec::new();
        for (at, group) in plan.groups.iter().enumerate() {
            let folded = server.is_some_and(|s| m.layout.read(cx).folded(s, &group.key));
            rows.push(PlannedRow {
                group: at,
                folded,
                channel: None,
            });
            let shown = (group.channels.iter())
                .filter_map(|row| plan.channel(shell, row, folded, cx))
                .map(|channel| PlannedRow {
                    group: at,
                    folded,
                    channel: Some(channel),
                });
            rows.extend(shown);
        }
        plan.rows = rows;
        plan
    }

    /// Whether the server has no channel to show.
    pub(super) fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// The row of channel `row`; `None` while it is left out.
    fn channel(
        &self,
        shell: &ServerShell,
        row: &Arc<ChannelRow>,
        folded: bool,
        cx: &App,
    ) -> Option<PlannedChannel> {
        let (m, id) = (shell.models.read(cx), row.id);
        let (session, tree) = (self.session, m.shown_tree().read(cx));
        let call = m.voice.read(cx).place();
        let is_text = row.kind != ChannelKind::Voice;
        let (unread, mentions) = session.map_or((0, 0), |s| m.activity.read(cx).unread(s, id));
        let muted = is_text && session.is_some_and(|s| m.muted(s, id, cx).is_some());
        // A voice row draws mentions only, a muted one too.
        let unread = is_text && !muted && unread > 0;
        let shown = FoldedRow {
            kind: row.kind,
            open: self.open == Some(id),
            unread,
            mentions,
            muted,
            occupied: !tree.voice_participants(id).is_empty()
                || (call.is_some() && call == session.map(|s| (s, id))),
        };
        let left_out = session.is_some_and(|s| m.left_out(s, id, shown.open, cx));
        (!left_out && (!folded || shown.shows())).then(|| PlannedChannel {
            row: Arc::clone(row),
            unread,
            mentions,
            muted,
        })
    }
}

impl ChannelList {
    pub(super) fn new(home: FocusHandle) -> Self {
        Self {
            keys: RowFocus::within(home),
            rows: VirtualRows::new(),
            lines: RefCell::default(),
            places: places::Places::default(),
        }
    }

    /// The list, which fills what it stands in.
    pub(super) fn element(
        &self,
        shell: &ServerShell,
        plan: Plan,
        cx: &mut Context<ServerShell>,
    ) -> Vec<AnyElement> {
        let ids = plan.rows.iter().filter_map(|row| {
            Some(RowId {
                session: plan.session,
                group: plan.groups.get(row.group)?.key.clone(),
                channel: row.channel.as_ref().map(|c| c.row.id),
            })
        });
        let (list, servers) = (self.rows.list(), shell.models.read(cx).servers.read(cx));
        (self.places).show(plan.session, &list, |s| servers.entry(s).is_some());
        self.rows.sync_focusable(ids.collect(), cx);
        self.places.go(&list);
        self.name_rows(shell, &plan, cx);
        let (me, plan) = (cx.weak_entity(), Rc::new(plan));
        let list = self.rows.element(move |ix, _, cx| {
            let row = me.update(cx, |shell, cx| row(shell, &plan, ix, cx));
            let (row, bare) = row.ok().flatten().unzip();
            let channel =
                |ix| (plan.rows.get(ix)).is_some_and(|r: &PlannedRow| r.channel.is_some());
            let after = channel(ix) && ix.checked_sub(1).is_some_and(channel);
            let bare = bare == Some(true) && channel(ix + 1);
            spaced(row, after, bare)
        });
        // Beside the bar.
        let list = list.pb(Theme::of(cx).space.s2).pr(px(3.));
        vec![
            barred_list(list, &self.rows.list(), Bar::List).into_any_element(),
            self.keys.entry().into_any_element(),
        ]
    }

    /// Tells the keyboard all the rows it can go to, those out of view too.
    fn name_rows(&self, shell: &ServerShell, plan: &Plan, cx: &App) {
        self.keys.begin_in(self.rows.list());
        let mut lines = Vec::with_capacity(plan.rows.len());
        let tree = shell.models.read(cx).shown_tree().read(cx);
        for (ix, row) in plan.rows.iter().enumerate() {
            let names = match (&row.channel, plan.groups.get(row.group)) {
                (Some(channel), _) => channel_keys(shell, plan, channel, row.folded, cx),
                (None, Some(group)) => {
                    let key = plan.session.and_then(|_| category_key(group));
                    key.map(ElementId::Name).into_iter().collect()
                }
                (None, None) => Vec::new(),
            };
            let room = (row.channel.as_ref()).filter(|c| !c.is_text());
            let status = plan.session.zip(room).map_or(0, |(session, c)| {
                voice_rooms::status_key::lines(shell, session, &c.row, cx)
            });
            let people = (row.channel.iter()).flat_map(|c| tree.voice_participants(c.row.id));
            let doing = people.filter(|p| p.doing.is_some()).count();
            lines.push((names.len(), status, doing));
            for name in names {
                self.keys.row_in(ix, name, cx);
            }
        }
        self.keys.end(plan.open.map(row_key).as_ref());
        // Somebody joined a voice channel out of view: it is higher now.
        // With another number of channels it may be any of them.
        let before = self.lines.replace(lines);
        let lines = self.lines.borrow();
        let other = before.len() != lines.len();
        for (ix, now) in lines.iter().enumerate() {
            if other || before.get(ix) != Some(now) {
                self.rows.resized(ix);
            }
        }
    }
}

/// The space above and below a channel's row.
const ROW_SPACE: Pixels = px(1.);

/// A row of a virtual list with the space it has below another channel. The
/// space of one overlaps that of the next, which rows of such a list do not
/// do: `after` another one it has none above, and one with a `bare` end has
/// some below.
pub(super) fn spaced(row: Option<AnyElement>, after: bool, bare: bool) -> AnyElement {
    div()
        .w_full()
        .when(bare, |d| d.pb(ROW_SPACE))
        .child(div().when(after, |d| d.mt(-ROW_SPACE)).children(row))
        .into_any_element()
}

/// Names a channel's row among the rows the keyboard goes through.
fn row_key(channel: ChannelId) -> ElementId {
    ("channel", channel.get().unsigned_abs()).into()
}

fn person_key(user: UserId) -> (&'static str, u64) {
    ("participant", user.get().unsigned_abs())
}

/// The rows of `channel` the keyboard goes to, from the top: its own, then
/// what stands under it.
fn channel_keys(
    shell: &ServerShell,
    plan: &Plan,
    channel: &PlannedChannel,
    folded: bool,
    cx: &App,
) -> Vec<ElementId> {
    let id = channel.row.id;
    let mut keys = vec![row_key(id)];
    let Some(session) = plan.session else {
        return keys;
    };
    if channel.is_text() {
        if !folded {
            keys.extend(followed_threads::keys(shell, session, &channel.row, cx));
        }
        return keys;
    }
    keys.extend(voice_rooms::status_key::of(
        shell,
        session,
        &channel.row,
        cx,
    ));
    let tree = shell.models.read(cx).shown_tree().read(cx);
    let people = tree.voice_participants(id).iter();
    keys.extend(people.flat_map(|p| {
        let own = plan.viewer == Some(p.user);
        let listen = voice_person::offers_listen(p, own).then(|| voice_person::listen_key(p.user));
        [Some(person_key(p.user).into()), listen]
            .into_iter()
            .flatten()
    }));
    keys
}

/// Row `ix` of `plan`, and whether it ends without space of its own.
fn row(
    shell: &ServerShell,
    plan: &Plan,
    ix: usize,
    cx: &mut Context<ServerShell>,
) -> Option<(AnyElement, bool)> {
    let planned = plan.rows.get(ix)?;
    let group = plan.groups.get(planned.group)?;
    let me = cx.weak_entity();
    let Some(channel) = &planned.channel else {
        let tree = shell.models.read(cx).shown_tree().read(cx);
        // Its channels may all be pinned: then it is not empty.
        let empty = !planned.folded
            && tree.groups().iter().all(|g| g.key != group.key)
            && group.key != GroupKey::Pinned;
        let below = empty.then(|| empty_category(group, cx));
        let header = category_row(shell, plan, ix, group, planned.folded, below, &me, cx);
        return Some((header, false));
    };
    let id = channel.row.id;
    let own = channel_row(shell, plan, ix, channel, &me, cx);
    let own =
        channel_moves::drag_channel(shell, plan.dragging(), &group.key, &channel.row, own, &me);
    let (all, bare) = if channel.is_text() {
        let threads = (plan.session.filter(|_| !planned.folded))
            .map(|s| followed_threads::rows(shell, ix, s, &channel.row, channel.muted, cx));
        match threads {
            Some(threads) if !threads.is_empty() => {
                // "N more" is their last line then.
                let bare = threads.len() > followed_threads::MAX_ROWS;
                (div().child(own).children(threads).into_any_element(), bare)
            }
            _ => (own, false),
        }
    } else {
        let mut parts = vec![own];
        let status = voice_rooms::status_line(shell, ix, plan.session, &channel.row, &me, cx);
        parts.extend(status);
        let tree = shell.models.read(cx).shown_tree().read(cx);
        let people = tree.voice_participants(id);
        let bare = !people.is_empty() || shell.rooms.writes(id);
        parts.extend((people.iter()).map(|p| person_row(shell, plan, ix, id, p, &me, cx)));
        (voice_rooms::room(id, parts, me.clone(), cx), bare)
    };
    let dragging = plan.dragging().is_some();
    let all = channel_moves::drop_on_channel(shell, dragging, &group.key, id, all, &me, cx);
    Some((all, bare))
}

impl Plan {
    pub(super) fn session(&self) -> Option<SessionId> {
        self.session
    }

    /// The session whose rows can be dragged.
    pub(super) fn dragging(&self) -> Option<SessionId> {
        self.session.filter(|_| self.manages)
    }
}

/// The channel's own row, with its menu.
fn channel_row(
    shell: &ServerShell,
    plan: &Plan,
    ix: usize,
    channel: &PlannedChannel,
    me: &WeakEntity<ServerShell>,
    cx: &App,
) -> AnyElement {
    let (ch, id, is_text) = (&channel.row, channel.row.id, channel.is_text());
    let keys = &shell.channel_rows.keys;
    let mut row = ChannelRowView::new(
        ("channel", id.get().unsigned_abs()),
        UserText::new(ch.name.to_string()),
        glyph(ch),
    )
    .active(plan.open == Some(id))
    .unread(channel.unread, channel.mentions)
    .muted(channel.muted)
    .focus(keys.drawn_row(ix, row_key(id), cx));
    if ch.nsfw {
        row = row.trailing(super::age_gate::mark(id, cx));
    }
    let join = me.clone();
    row = if is_text {
        row.on_click(move |_, cx| {
            join.update(cx, |s, cx| s.select_channel(id, cx)).ok();
        })
    } else {
        // A voice channel's row joins it (D-27).
        voice_rooms::row_marks(shell, plan.session, ch, row, cx).on_click(move |_, cx| {
            join.update(cx, |s, cx| s.click_voice_channel(id, cx)).ok();
        })
    };
    let el = div()
        .id(("channel-menu", id.get().unsigned_abs()))
        .debug_selector(move || format!("channel-{id}"))
        .child(row);
    with_menu(shell, plan, id, is_text, el, cx)
}

/// Somebody in voice channel `id`.
fn person_row(
    shell: &ServerShell,
    plan: &Plan,
    ix: usize,
    id: ChannelId,
    p: &VoiceParticipant,
    me: &WeakEntity<ServerShell>,
    cx: &App,
) -> AnyElement {
    let session = plan.session;
    let name = if p.name.is_empty() {
        Text::new(Key::VoiceUnknownMember).resolve()
    } else {
        SharedString::from(p.name.to_string())
    };
    let mut row =
        VoiceParticipantRow::new(person_key(p.user), UserText::new(name.clone()), p.speaking)
            .video(p.camera, p.live)
            .picture(session.and_then(|s| {
                let spot = Spot("participant", p.user.get());
                member_picture(shell.models.read(cx), s, p.user, spot, cx)
            }));
    if session.is_some() {
        let keys = &shell.channel_rows.keys;
        row = row.focus(keys.drawn_row(ix, person_key(p.user), cx));
    }
    if shell.click_shows(id, p, cx) {
        let (me, user) = (me.clone(), p.user);
        row = row.on_click(move |_, cx| {
            me.update(cx, |s, cx| s.click_participant(id, user, cx))
                .ok();
        });
    } else if let Some(session) = session {
        row = row.on_person(opens_profile(Person {
            session,
            user: p.user,
        }));
    }
    let own = plan.viewer == Some(p.user);
    row = voice_person::doing_and_music(row, (shell, ix), p, own, &name, cx);
    if let Some(silence) = p.silence {
        row = row.mark(silence_mark(silence));
    }
    if let Some(session) = session.filter(|_| !own) {
        if shell.chat.peer_sound(session, p.user, cx).heard().percent() == 0 {
            row = row.mark(ParticipantMark {
                icon: IconName::VolumeX,
                danger: false,
                tooltip: Some(Key::ParticipantMutedForYou),
            });
        }
        let (shell, user) = (me.clone(), p.user);
        row = row.on_menu(move |at, window, cx| {
            drop(shell.update(cx, |s, cx| {
                s.open_volume_menu(session, user, at, window, cx);
            }));
        });
    }
    if let (Some(session), Some(shield)) = (session, &p.shield) {
        let (size, shell) = (16., me);
        let key = shield
            .not_decrypted
            .then(|| not_decrypted_mark(p.user, size, cx));
        row = row.end(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(key)
                .child(shield_mark(shell, session, p.user, shield, size, cx))
                .into_any_element(),
        );
    }
    let row = row.into_any_element();
    voice_rooms::draggable(shell, session, id, p.user, name, row, cx)
}
