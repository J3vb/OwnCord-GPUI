//! `ViewModels`: routes delta groups from the event pump to the entities
//! and notifies only the entities that changed (section 4.7: chatty data
//! never wakes the message list).

mod ended;
mod music;

pub use ended::ENDED_COVER;

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Context, Entity, Subscription, Task, WeakEntity};
use jiff::tz::TimeZone;
use owncord_bridge::{EventPump, PumpBudget, Wake};
use owncord_client::notify::Level;
use owncord_client::notify_choices::{AdminLevels, Mute};
use owncord_client::platform::deep_link::InviteInput;
use owncord_client::platform::server_key_for;
use owncord_client::types::{
    CallStatus, CameraState, ChannelId, ChannelKind, ChannelPlace, ChannelRow, DeltaGroup,
    DeltaKind, EmojiRow, ServerPolicies, SessionId, SharedAccumulator, SoundShareState, StickerRow,
    UserId, VoiceRoom, WindowKey, voice_chat_on,
};

use crate::activity::{Activity, Quiet, UnreadCounts};
use crate::blocks::Blocks;
use crate::call_grid::{CallGrid, CallPerson, CallViewChoices};
use crate::calls::{DmCallView, DmCalls};
use crate::channel_tree::{ChannelGroup, ChannelTree};
use crate::composer_draft::ComposerDrafts;
use crate::direct::DirectMessages;
use crate::emoji_catalog::RecentEmoji;
use crate::forum_view::ForumChoices;
use crate::layout::Layout;
use crate::member_list::{Member, MemberList};
use crate::message_window::MessageWindow;
use crate::moderation::ModerationSignals;
use crate::navigator::{GonePlace, Navigator, OnConnect};
use crate::notify_levels::NotifyLevels;
use crate::pins::PinChanges;
use crate::requests::DmRequests;
use crate::rights::{Right, Rights};
use crate::room_info::{RoomInfo, room_info};
use crate::server_list::{ServerEntry, ServerList};
use crate::sidebar_pins::SidebarPins;
use crate::source::AccumulatorSource;
use crate::threads::ThreadList;
use crate::time_formats::TimeFormats;
use crate::voice::{Moderation, VoiceCall, VoiceControl, VoiceRoster};
use crate::voice_channel::{VoiceModeration, voice_moderation};
use crate::voice_doing;

/// Most ended sessions remembered (their late groups are dropped). Session
/// ids only grow, so older ones are covered by [`ViewModels::floor`].
const ENDED_KEPT: usize = 64;

/// What one group did (tests and counters).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    /// The group belonged to an ended session and was dropped.
    pub dropped: bool,
    /// The channel tree changed.
    pub tree: bool,
    /// The member list changed.
    pub members: bool,
    /// Unread counters or typing changed.
    pub activity: bool,
    /// The DM list changed.
    pub dms: bool,
    /// The waiting message requests changed.
    pub requests: bool,
    /// The blocked users changed.
    pub blocks: bool,
    /// Message windows that changed.
    pub windows: usize,
    /// The group ended its session.
    pub ended: bool,
}

/// Called once per applied `SessionEnded` barrier (the app passes
/// `ClientHandle::ack_session_ended`).
pub type OnSessionEnded = Rc<dyn Fn(SessionId)>;

/// What [`ViewModels::open_invite`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InviteOutcome {
    /// The invite's server is signed in to already: it is shown.
    AlreadyIn,
    /// The sign-in screen takes the invite.
    Asked,
}

/// The app's view-model entities and the delta routing between them.
pub struct ViewModels {
    /// The server list (top bar).
    pub servers: Entity<ServerList>,
    /// The channel tree of the session shown ([`ViewModels::shown_tree`]).
    shown_tree: Entity<ChannelTree>,
    /// The member list of the session shown ([`ViewModels::shown_members`]).
    shown_members: Entity<MemberList>,
    /// Unread counters and typing, by session.
    pub activity: Entity<Activity>,
    /// The open DMs, by session.
    pub direct: Entity<DirectMessages>,
    /// The waiting DM message requests, by session (D-136).
    pub requests: Entity<DmRequests>,
    /// The users the viewer has blocked, by session (D-174).
    pub blocks: Entity<Blocks>,
    /// Navigation.
    pub navigator: Entity<Navigator>,
    /// Unsent composer text per conversation (no observers).
    pub drafts: Entity<ComposerDrafts>,
    /// The call and the user's own mute and deafen (voice panel, user bar).
    pub voice: Entity<VoiceCall>,
    /// DM calls: what rings, the user's own ring, by session.
    pub calls: Entity<DmCalls>,
    /// The call view: who is in the call and the tiles of their videos.
    pub call_grid: Entity<CallGrid>,
    /// Pin changes per channel (the pins list).
    pub pins: Entity<PinChanges>,
    /// When something changed that moderation screens read.
    pub moderation_signals: Entity<ModerationSignals>,
    /// The channels and DMs pinned in the sidebar, by session (D-370).
    pub sidebar_pins: Entity<SidebarPins>,
    /// The threads each session knows (chips, the thread panel).
    pub threads: Entity<ThreadList>,
    /// How forums are drawn.
    pub forum_choices: Entity<ForumChoices>,
    /// The user's notification levels and mutes, by server.
    pub notify_levels: Entity<NotifyLevels>,
    /// How the user left the window, by server.
    pub layout: Entity<Layout>,
    /// The emoji the viewer picked last (picker, quick reactions).
    pub recent_emoji: Entity<RecentEmoji>,
    /// Who is in which voice channel, per session.
    rosters: HashMap<SessionId, VoiceRoster>,
    /// Each session's channels: the tree holds only the one on screen.
    channels: HashMap<SessionId, Arc<[Arc<ChannelRow>]>>,
    /// The running session of each voice channel in use, per session.
    rooms: HashMap<SessionId, Arc<[VoiceRoom]>>,
    /// Each session's server policies (link cards, upload limits).
    policies: HashMap<SessionId, Arc<ServerPolicies>>,
    /// Each session's custom emoji.
    emoji: HashMap<SessionId, Arc<[Arc<EmojiRow>]>>,
    /// Each session's stickers.
    stickers: HashMap<SessionId, Arc<[Arc<StickerRow>]>>,
    /// The message windows of [`ViewModels::held`] only: a server that is
    /// not shown keeps no messages (section 4.9).
    windows: HashMap<WindowKey, Entity<MessageWindow>>,
    /// The session `tree`, `members` and `windows` belong to: the one shown
    /// (or shown last, under the sign-in screen).
    held: Option<SessionId>,
    /// The session the navigator showed at its last change.
    shown: Option<SessionId>,
    /// The channels and members of the other live sessions.
    rest: HashMap<SessionId, Rest>,
    _follow: Subscription,
    tz: TimeZone,
    /// How dates and times are written.
    pub times: Entity<TimeFormats>,
    ended: Vec<SessionId>,
    floor: u64,
    on_ended: OnSessionEnded,
}

/// What a session keeps while another one is shown.
#[derive(Debug, Default)]
struct Rest {
    tree: ChannelTree,
    members: MemberList,
}

impl std::fmt::Debug for ViewModels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewModels")
            .field("windows", &self.windows.len())
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

impl ViewModels {
    /// Calls `f` when `models` or any of its entities notifies: what a view
    /// that is drawn again only on demand listens to.
    pub fn observe_all<V: 'static>(
        models: &Entity<Self>,
        cx: &mut Context<V>,
        f: impl Fn(&mut V, &mut Context<V>) + Clone + 'static,
    ) -> Vec<Subscription> {
        fn on<V: 'static, T: 'static>(
            entity: &Entity<T>,
            cx: &mut Context<V>,
            f: impl Fn(&mut V, &mut Context<V>) + 'static,
        ) -> Subscription {
            cx.observe(entity, move |view, _, cx| f(view, cx))
        }
        let m = models.read(cx);
        // Named one by one, so a new entity does not compile until it is
        // listed here.
        let Self {
            servers,
            shown_tree,
            shown_members,
            activity,
            direct,
            requests,
            blocks,
            navigator,
            drafts,
            voice,
            calls,
            call_grid,
            pins,
            moderation_signals,
            sidebar_pins,
            threads,
            forum_choices,
            notify_levels,
            layout,
            recent_emoji,
            times,
            rosters: _,
            channels: _,
            rooms: _,
            policies: _,
            emoji: _,
            stickers: _,
            windows: _,
            held: _,
            shown: _,
            rest: _,
            _follow: _,
            tz: _,
            ended: _,
            floor: _,
            on_ended: _,
        } = m;
        let (servers, tree, members) = (servers.clone(), shown_tree.clone(), shown_members.clone());
        let (activity, direct, requests) = (activity.clone(), direct.clone(), requests.clone());
        let (blocks, navigator, drafts) = (blocks.clone(), navigator.clone(), drafts.clone());
        let (voice, calls, call_grid) = (voice.clone(), calls.clone(), call_grid.clone());
        let (pins, sidebar_pins, threads) = (pins.clone(), sidebar_pins.clone(), threads.clone());
        let (notify_levels, layout) = (notify_levels.clone(), layout.clone());
        let forum_choices = forum_choices.clone();
        let (recent_emoji, times) = (recent_emoji.clone(), times.clone());
        let moderation_signals = moderation_signals.clone();
        vec![
            on(models, cx, f.clone()),
            on(&servers, cx, f.clone()),
            on(&tree, cx, f.clone()),
            on(&members, cx, f.clone()),
            on(&activity, cx, f.clone()),
            on(&direct, cx, f.clone()),
            on(&requests, cx, f.clone()),
            on(&blocks, cx, f.clone()),
            on(&navigator, cx, f.clone()),
            on(&drafts, cx, f.clone()),
            on(&voice, cx, f.clone()),
            on(&calls, cx, f.clone()),
            on(&call_grid, cx, f.clone()),
            on(&pins, cx, f.clone()),
            on(&moderation_signals, cx, f.clone()),
            on(&sidebar_pins, cx, f.clone()),
            on(&threads, cx, f.clone()),
            on(&forum_choices, cx, f.clone()),
            on(&notify_levels, cx, f.clone()),
            on(&layout, cx, f.clone()),
            on(&recent_emoji, cx, f.clone()),
            on(&times, cx, f),
        ]
    }

    /// Creates the entities. Times are shown in `tz` (read once at start,
    /// off the frame path).
    pub fn new(cx: &mut Context<Self>, tz: TimeZone, on_ended: OnSessionEnded) -> Self {
        let navigator = cx.new(|_| Navigator::new());
        // Registered before any view's, so they find the session's own tree.
        let follow = cx.observe(&navigator, |m, _, cx| m.follow_navigator(cx));
        Self {
            servers: cx.new(|_| ServerList::new()),
            shown_tree: cx.new(|_| ChannelTree::new()),
            shown_members: cx.new(|_| MemberList::new()),
            activity: cx.new(|_| Activity::new()),
            direct: cx.new(|_| DirectMessages::new()),
            requests: cx.new(|_| DmRequests::new()),
            blocks: cx.new(|_| Blocks::new()),
            navigator,
            drafts: cx.new(|_| ComposerDrafts::new()),
            voice: cx.new(|_| VoiceCall::new()),
            calls: cx.new(|_| DmCalls::new()),
            call_grid: cx.new(|_| CallGrid::new()),
            pins: cx.new(|_| PinChanges::new()),
            moderation_signals: cx.new(|_| ModerationSignals::default()),
            sidebar_pins: cx.new(|_| SidebarPins::new()),
            threads: cx.new(|_| ThreadList::new()),
            forum_choices: cx.new(|_| ForumChoices::default()),
            notify_levels: cx.new(|_| NotifyLevels::default()),
            layout: cx.new(|_| Layout::default()),
            recent_emoji: cx.new(|_| RecentEmoji::new()),
            rosters: HashMap::new(),
            channels: HashMap::new(),
            rooms: HashMap::new(),
            policies: HashMap::new(),
            emoji: HashMap::new(),
            stickers: HashMap::new(),
            windows: HashMap::new(),
            held: None,
            shown: None,
            rest: HashMap::new(),
            _follow: follow,
            tz,
            times: cx.new(|_| TimeFormats::default()),
            ended: Vec::new(),
            floor: 0,
            on_ended,
        }
    }

    /// `session`'s server policies; the defaults until its `auth_ok`.
    pub fn policies(&self, session: SessionId) -> Arc<ServerPolicies> {
        self.policies.get(&session).cloned().unwrap_or_default()
    }

    /// The welcome message of `session`'s server, until the user closed it.
    pub fn welcome(&self, session: SessionId, cx: &App) -> Option<Arc<str>> {
        let text = self.policies.get(&session)?.welcome.clone()?;
        let server = self.server_key(session, cx)?;
        let closed = self.layout.read(cx).welcome_closed(server, &text);
        (!closed).then_some(text)
    }

    /// The viewer's row in the member list on screen: the truth about their
    /// status (D-265).
    pub fn own_member<'a>(&self, cx: &'a App) -> Option<&'a Member> {
        let members = self.shown_members.read(cx);
        let session = members.session()?;
        let servers = self.servers.read(cx).entries();
        let me = servers.iter().find(|e| e.session == Some(session))?.user?;
        members.members().iter().find(|m| m.user == me)
    }

    /// Channel `channel` of `session`, on screen or not.
    pub fn channel(&self, session: SessionId, channel: ChannelId) -> Option<&Arc<ChannelRow>> {
        let list = self.channels.get(&session)?;
        list.iter().find(|c| c.id == channel)
    }

    /// The notification level in force for `channel` of `session`: the
    /// user's choices, then the admin's defaults (D-232).
    pub fn notify_level(&self, session: SessionId, channel: ChannelId, cx: &App) -> Level {
        self.level_of(session, cx, |levels, key| {
            levels.level(key, channel, self.admin_levels(session, channel))
        })
    }

    /// The level `channel` of `session` follows without one of its own.
    pub fn inherited_level(&self, session: SessionId, channel: ChannelId, cx: &App) -> Level {
        self.level_of(session, cx, |levels, key| {
            levels.inherited(key, self.admin_levels(session, channel))
        })
    }

    fn admin_levels(&self, session: SessionId, channel: ChannelId) -> AdminLevels {
        AdminLevels {
            server: self
                .policies
                .get(&session)
                .map(|p| p.notification_default)
                .unwrap_or_default(),
            channel: self
                .channel(session, channel)
                .map(|c| c.notification_default)
                .unwrap_or_default(),
        }
    }

    fn level_of(
        &self,
        session: SessionId,
        cx: &App,
        ask: impl FnOnce(&NotifyLevels, &str) -> Level,
    ) -> Level {
        let levels = self.notify_levels.read(cx);
        match self.server_key(session, cx) {
            Some(key) => ask(levels, key),
            None => levels.global(),
        }
    }

    /// The mute of `channel` of `session` that holds now.
    pub fn muted(&self, session: SessionId, channel: ChannelId, cx: &App) -> Option<Mute> {
        let key = self.server_key(session, cx)?;
        self.notify_levels.read(cx).muted(key, channel)
    }

    /// `session`'s unread state as the user's mutes and levels leave it.
    pub fn unread_counts(&self, session: SessionId, cx: &App) -> UnreadCounts {
        self.activity.read(cx).counts(session, |channel| Quiet {
            muted: self.muted(session, channel, cx).is_some(),
            nothing: self.notify_level(session, channel, cx) == Level::Nothing,
        })
    }

    /// `session` has its server tab now: what its first deltas left out
    /// because they came before the tab, and the DM tabs its server had.
    pub fn signed_in(&self, session: SessionId, cx: &mut App) {
        self.refresh_unread(session, cx);
        let user = self.servers.read(cx).user(session);
        let Some((server, user)) = self.server_key(session, cx).zip(user) else {
            return;
        };
        let saved = self.layout.read(cx).dm_tabs(server, user);
        self.navigator.update(cx, |n, cx| {
            if n.restore_dm_tabs(session, &saved) {
                cx.notify();
            }
        });
    }

    /// Shows the member list, the recent emoji and the skin tone as the last
    /// run left them, and saves them and the DM tabs as they change, while
    /// the subscription lives.
    pub fn follow_layout(models: &Entity<Self>, cx: &mut App) -> Subscription {
        let m = models.read(cx);
        let (navigator, layout) = (m.navigator.clone(), m.layout.clone());
        let (servers, recent) = (m.servers.clone(), m.recent_emoji.clone());
        let open = !layout.read(cx).members_hidden();
        navigator.update(cx, |n, cx| {
            if n.show_members(open) {
                cx.notify();
            }
        });
        let kept = layout.read(cx).recent_emoji();
        recent.update(cx, |r, cx| {
            *r = kept;
            cx.notify();
        });
        let emoji_layout = layout.clone();
        let emoji = cx.observe(&recent, move |recent, cx| {
            emoji_layout.update(cx, |l, cx| l.set_recent_emoji(recent.read(cx)));
        });
        let shown = cx.observe(&navigator, move |navigator, cx| {
            let nav = navigator.read(cx);
            let hidden = !nav.members_open();
            let shown = nav.session().and_then(|s| servers.read(cx).entry(s));
            let shown = shown.map(|e| Arc::clone(&e.key));
            let tabs: Vec<_> = nav
                .dm_tabs_to_save()
                .filter_map(|(session, tabs)| {
                    let server = servers.read(cx).entry(session)?;
                    Some((Arc::clone(&server.key), server.user?, tabs.to_vec()))
                })
                .collect();
            // Nothing draws by these: no notify.
            layout.update(cx, |l, _| {
                l.set_members_hidden(hidden);
                if let Some(server) = shown {
                    l.set_shown_server(&server);
                }
                for (server, user, tabs) in tabs {
                    l.set_dm_tabs(&server, user, &tabs);
                }
            });
        });
        Subscription::join(emoji, shown)
    }

    /// Puts [`Self::unread_counts`] on `session`'s server tab.
    fn refresh_unread(&self, session: SessionId, cx: &mut App) {
        let counts = self.unread_counts(session, cx);
        self.servers.update(cx, |s, cx| {
            if s.set_unread(session, counts.unread, counts.mentions)
                | s.set_direct(session, counts.direct)
            {
                cx.notify();
            }
        });
    }

    /// Counts every session's unread state again whenever the user's mutes
    /// or levels change, while the subscription lives.
    pub fn follow_levels(models: &Entity<Self>, cx: &mut App) -> Subscription {
        let (levels, weak) = (models.read(cx).notify_levels.clone(), models.downgrade());
        cx.observe(&levels, move |_, cx| {
            let Some(models) = weak.upgrade() else {
                return;
            };
            models.update(cx, |m, cx| {
                let entries = m.servers.read(cx).entries();
                let sessions: Vec<_> = entries.iter().filter_map(|e| e.session).collect();
                for session in sessions {
                    m.refresh_unread(session, cx);
                }
            });
        })
    }

    /// The server key of `session`: what saved choices are kept under.
    pub fn server_key<'a>(&self, session: SessionId, cx: &'a App) -> Option<&'a Arc<str>> {
        self.servers.read(cx).entry(session).map(|e| &e.key)
    }

    /// What the signed-in user's roles allow on `session`'s server; nothing
    /// until its members and roles came.
    pub fn rights(&self, session: SessionId, cx: &App) -> Rights {
        let me = self.servers.read(cx).user(session);
        let list = self.members_of(session, cx);
        let (Some(me), Some(list)) = (me, list) else {
            return Rights::default();
        };
        let row = list.members().iter().find(|m| m.user == me);
        row.map_or(Rights::default(), |m| {
            Rights::of(list.roles(), &m.row.role_ids)
        })
    }

    /// The groups of the server on screen as `session`'s sidebar draws them:
    /// with the empty categories for someone who manages the channels.
    pub fn sidebar_groups(&self, session: SessionId, cx: &App) -> Vec<ChannelGroup> {
        let (tree, pins) = (self.shown_tree.read(cx), self.sidebar_pins.read(cx));
        if self.rights(session, cx).has(Right::MANAGE_CHANNELS) {
            tree.managed_sidebar(pins)
        } else {
            tree.sidebar(pins).into_owned()
        }
    }

    /// Shows a move of `session`'s channels at once
    /// ([`ChannelTree::show_moved`]).
    pub fn show_moved(
        &mut self,
        session: SessionId,
        places: &[ChannelPlace],
        cx: &mut Context<Self>,
    ) -> u64 {
        if self.held == Some(session) {
            self.shown_tree.update(cx, |t, cx| {
                cx.notify();
                t.show_moved(places)
            })
        } else {
            let rest = self.rest.get_mut(&session);
            rest.map_or(0, |r| r.tree.show_moved(places))
        }
    }

    /// Ends move `by` of `session`'s tree ([`ChannelTree::end_moved`]), on
    /// screen or not.
    pub fn end_moved(&mut self, session: SessionId, by: u64, cx: &mut Context<Self>) {
        if self.held == Some(session) {
            self.shown_tree.update(cx, |t, cx| {
                if t.end_moved(by) {
                    cx.notify();
                }
            });
        } else if let Some(rest) = self.rest.get_mut(&session) {
            rest.tree.end_moved(by);
        }
    }

    /// Whether the sidebar and the channel steps leave out `channel` of
    /// `session`: a muted one while the user hides those, unless it is
    /// `open` or holds a mention.
    pub fn left_out(&self, session: SessionId, channel: ChannelId, open: bool, cx: &App) -> bool {
        self.layout.read(cx).hide_muted()
            && !open
            && self.muted(session, channel, cx).is_some()
            && self.activity.read(cx).unread(session, channel).1 == 0
    }

    /// Whether `session`'s server has threads (a message may start one).
    pub fn threads_enabled(&self, session: SessionId) -> bool {
        self.policies.get(&session).is_some_and(|p| p.threads)
    }

    /// Whether `session`'s server scales big pictures. Until its policies are
    /// known it counts as one that does, so a warm start finds the previews
    /// it kept on disk.
    pub fn picture_previews(&self, session: SessionId) -> bool {
        (self.policies.get(&session)).is_none_or(|p| p.upload.thumbnails)
    }

    /// Whether `session`'s server builds link cards (read per drawn row,
    /// so no allocation).
    pub fn link_cards(&self, session: SessionId) -> bool {
        self.policies.get(&session).is_some_and(|p| p.link_cards)
    }

    /// The custom emoji of `session`'s server; empty until they are read.
    pub fn emoji(&self, session: SessionId) -> &[Arc<EmojiRow>] {
        self.emoji.get(&session).map_or(&[], |e| &**e)
    }

    /// The stickers of `session`'s server, by name; the server list tells
    /// when they change.
    pub fn stickers(&self, session: SessionId) -> &[Arc<StickerRow>] {
        self.stickers.get(&session).map_or(&[], |s| &**s)
    }

    /// Whether the server's own emoji are known: before, a `:shortcode:`
    /// may be one of them.
    pub fn emoji_known(&self, session: SessionId) -> bool {
        self.emoji.contains_key(&session)
    }

    /// `text` as it is sent to `session`: typed `:joy:` shortcodes become
    /// their emoji in the chosen skin tone, except the server's own, which are sent as typed.
    pub fn with_emoji(&self, session: SessionId, text: &str, cx: &App) -> String {
        if !self.emoji_known(session) {
            return text.to_owned();
        }
        let own = self.emoji(session);
        let catalog = crate::EmojiCatalog::get();
        let tone = self.recent_emoji.read(cx).tone();
        owncord_text::shortcodes::replace_shortcodes(text, |name| {
            if own.iter().any(|e| *e.shortcode == *name) {
                return None;
            }
            catalog.by_name(name).map(|ch| tone.apply(ch))
        })
    }

    /// Another server is shown: its channels and members take the place of
    /// the ones held so far, and the message windows go.
    fn follow_navigator(&mut self, cx: &mut App) {
        let shown = self.navigator.read(cx).session();
        if shown == self.shown {
            return;
        }
        self.shown = shown;
        let Some(session) = shown else {
            // The sign-in screen covers it; coming back is a new visit,
            // which sends the open windows again.
            self.windows.clear();
            return;
        };
        self.servers.update(cx, |s, cx| {
            if s.activate(session) {
                cx.notify();
            }
        });
        if self.held == Some(session) {
            // Its first rows may have arrived before it was shown.
            return;
        }
        self.windows.clear();
        let next = self.rest.remove(&session).unwrap_or_default();
        let before = Rest {
            tree: self
                .shown_tree
                .update(cx, |t, _| std::mem::replace(t, next.tree)),
            members: self
                .shown_members
                .update(cx, |m, _| std::mem::replace(m, next.members)),
        };
        if let Some(held) = self.held.replace(session) {
            self.rest.insert(held, before);
        }
        self.refresh_voice(cx);
        self.shown_tree.update(cx, |_, cx| cx.notify());
        self.shown_members.update(cx, |m, cx| {
            m.regroup();
            cx.notify();
        });
    }

    /// Whether `tree`, `members` and `windows` are `session`'s. The first
    /// session takes them, unless another one is shown. One with lists of its
    /// own in `rest` gets them back when it is shown.
    fn holds(&mut self, session: SessionId) -> bool {
        if self.held.is_none()
            && self.shown.is_none_or(|s| s == session)
            && !self.rest.contains_key(&session)
        {
            self.held = Some(session);
        }
        self.held == Some(session)
    }

    /// The channel tree of the session on screen. Code about a given
    /// session (a call, a notification) uses [`ViewModels::tree_of`].
    pub fn shown_tree(&self) -> &Entity<ChannelTree> {
        &self.shown_tree
    }

    /// The member list of the session on screen. Code about a given
    /// session uses [`ViewModels::members_of`].
    pub fn shown_members(&self) -> &Entity<MemberList> {
        &self.shown_members
    }

    /// The channel tree of `session`, shown or not.
    pub fn tree_of<'a>(&'a self, session: SessionId, cx: &'a App) -> Option<&'a ChannelTree> {
        if self.held == Some(session) {
            Some(self.shown_tree.read(cx))
        } else {
            self.rest.get(&session).map(|r| &r.tree)
        }
    }

    /// The member list of `session`, shown or not.
    pub fn members_of<'a>(&'a self, session: SessionId, cx: &'a App) -> Option<&'a MemberList> {
        if self.held == Some(session) {
            Some(self.shown_members.read(cx))
        } else {
            self.rest.get(&session).map(|r| &r.members)
        }
    }

    /// What the signed-in user of `server` is called there now: the name in
    /// its member list, or the one from the sign-in until that list comes.
    pub fn own_name(&self, server: &ServerEntry, cx: &App) -> Option<Arc<str>> {
        let member = (server.session.zip(server.user))
            .and_then(|(session, me)| self.members_of(session, cx)?.member(me));
        member.map_or_else(|| server.user_name.clone(), |m| Some(m.name.clone()))
    }

    /// The picture of the member `user` of `session`, as the server names
    /// it; `None` without one.
    pub fn avatar_of(&self, session: SessionId, user: UserId, cx: &App) -> Option<Arc<str>> {
        let member = self.members_of(session, cx)?.member(user)?;
        member.row.avatar.clone().filter(|a| !a.is_empty())
    }

    /// The live session of the server `key`.
    pub fn session_of(&self, key: &str, cx: &App) -> Option<SessionId> {
        let servers = self.servers.read(cx);
        let entry = servers.entries().iter().find(|e| *e.key == *key)?;
        entry.session
    }

    /// Takes an invite from a link: shows its server when the user is signed
    /// in there, else the sign-in screen. Nobody is signed out for it.
    pub fn open_invite(this: &Entity<Self>, invite: InviteInput, cx: &mut App) -> InviteOutcome {
        let m = this.read(cx);
        let session = invite
            .host
            .as_ref()
            .and_then(server_key_for)
            .and_then(|key| m.session_of(key.as_str(), cx));
        let navigator = m.navigator.clone();
        navigator.update(cx, |n, cx| {
            match session {
                Some(session) => {
                    n.open_server(session);
                }
                None => n.go_to_connect(OnConnect::Invite(invite)),
            }
            cx.notify();
        });
        if session.is_some() {
            InviteOutcome::AlreadyIn
        } else {
            InviteOutcome::Asked
        }
    }

    /// The time zone message times are shown in.
    pub fn tz(&self) -> &TimeZone {
        &self.tz
    }

    /// Tells the open windows whose messages fold away; adds the ones that
    /// changed to `touched`.
    fn fold_blocked(&self, session: SessionId, touched: &mut Vec<WindowKey>, cx: &mut App) {
        let users = self.blocks.read(cx).users(session).to_vec();
        for (key, w) in &self.windows {
            if w.update(cx, |w, _| w.set_blocked(&users)) && !touched.contains(key) {
                touched.push(*key);
            }
        }
    }

    /// Every open window measures its rows again: something every row
    /// draws by changed outside the deltas (the choice for content from
    /// other sites, UI-21).
    pub fn redraw_windows(&self, cx: &mut App) {
        for w in self.windows.values() {
            w.update(cx, |w, cx| {
                w.redraw_all();
                cx.notify();
            });
        }
    }

    /// The window entity for `key` if one exists; never creates one.
    pub fn open_window(&self, key: WindowKey) -> Option<&Entity<MessageWindow>> {
        self.windows.get(&key)
    }

    /// The window entity for `key`, created empty on first use.
    pub fn window(&mut self, key: WindowKey, cx: &mut App) -> Entity<MessageWindow> {
        let tz = self.tz.clone();
        let blocked = self
            .held
            .map_or_else(Vec::new, |s| self.blocks.read(cx).users(s).to_vec());
        self.windows
            .entry(key)
            .or_insert_with(|| {
                cx.new(|_| {
                    let mut w = MessageWindow::new(key, tz);
                    w.set_blocked(&blocked);
                    w
                })
            })
            .clone()
    }

    fn is_ended(&self, s: SessionId) -> bool {
        s.get() <= self.floor || self.ended.contains(&s)
    }

    fn remember_ended(&mut self, s: SessionId) {
        self.ended.push(s);
        if self.ended.len() > ENDED_KEPT {
            // Keep the newest; everything up to the oldest dropped id is
            // covered by the floor (session ids only grow).
            self.ended.sort_unstable();
            let cut = self.ended.len() - ENDED_KEPT;
            if let Some(last) = self.ended.drain(..cut).next_back() {
                self.floor = self.floor.max(last.get());
            }
        }
    }

    /// Applies one group: whole, in order, then one notify per changed
    /// entity.
    pub fn apply_group(&mut self, group: DeltaGroup, cx: &mut App) -> Applied {
        let session = group.session_id;
        if self.is_ended(session) {
            return Applied {
                dropped: true,
                ..Applied::default()
            };
        }
        let holds = self.holds(session);
        let mut out = Applied::default();
        let mut touched: Vec<WindowKey> = Vec::new();
        // The participants are rebuilt once per group, when the roster, the
        // tree or the names they show changed.
        let mut voice = false;
        let mut names = false;
        let mut pins = false;
        let mut calls = false;
        let mut emoji_set = false;
        let mut sidebar = false;
        let mut chat = false;
        for delta in &group.deltas {
            match &delta.kind {
                DeltaKind::VoiceRosterChanged { roster, resyncs } => {
                    let known = self.rosters.entry(session).or_default();
                    known.set(session, Arc::clone(roster));
                    known.set_resyncs(*resyncs);
                    voice = true;
                    // Who is in a DM's call is part of what the DM shows.
                    calls = true;
                }
                DeltaKind::VoiceRoomsChanged { rooms } => {
                    self.rooms.insert(session, Arc::clone(rooms));
                    voice = true;
                }
                DeltaKind::CallsChanged { .. } => {
                    calls |= self.calls.update(cx, |c, _| c.apply(delta));
                }
                DeltaKind::ChannelTreeChanged { .. } | DeltaKind::ChannelRemoved { .. } => {
                    voice = true;
                    names = true;
                    chat = true;
                    match &delta.kind {
                        DeltaKind::ChannelTreeChanged { channels } => {
                            self.channels.insert(session, Arc::clone(channels));
                        }
                        DeltaKind::ChannelRemoved { channel } => {
                            if let Some(list) = self.channels.get_mut(&session) {
                                *list = list.iter().filter(|c| c.id != *channel).cloned().collect();
                            }
                        }
                        _ => {}
                    }
                    if holds {
                        out.tree |= self.shown_tree.update(cx, |t, _| t.apply(delta));
                    } else {
                        self.rest.entry(session).or_default().tree.apply(delta);
                    }
                    if let DeltaKind::ChannelRemoved { channel } = &delta.kind {
                        if holds {
                            self.windows.remove(&WindowKey(*channel));
                        }
                        self.drafts
                            .update(cx, |d, _| d.channel_removed(session, *channel));
                        out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                        let gone = match self.direct.read(cx).entry(session, *channel) {
                            Some(dm) if dm.row.is_group => GonePlace::Group,
                            Some(_) => GonePlace::Dm,
                            None => GonePlace::Channel,
                        };
                        // Leave the channel before observers of the tree
                        // look for it (the shell then opens the first one).
                        self.navigator.update(cx, |n, cx| {
                            if n.channel_removed(session, *channel, gone) {
                                cx.notify();
                            }
                        });
                    }
                }
                DeltaKind::CategoriesChanged { .. } => {
                    if holds {
                        out.tree |= self.shown_tree.update(cx, |t, _| t.apply(delta));
                    } else {
                        self.rest.entry(session).or_default().tree.apply(delta);
                    }
                }
                DeltaKind::ThreadsChanged { threads } => {
                    self.threads.update(cx, |t, cx| {
                        t.set(session, Arc::clone(threads));
                        cx.notify();
                    });
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                }
                DeltaKind::PoliciesChanged { policies } => {
                    let cards = self.link_cards(session) != policies.link_cards;
                    // Whether a channel takes messages follows the first two,
                    // and whether it lists its threads the last.
                    let held = self.policies(session);
                    out.tree |= held.voice_text_chat != policies.voice_text_chat
                        || held.new_member_wait_until_ms != policies.new_member_wait_until_ms
                        || held.threads != policies.threads;
                    let followed = held.upload != policies.upload
                        || held.shows_games() != policies.shows_games()
                        || held.welcome != policies.welcome;
                    let level = held.notification_default;
                    chat |= held.voice_text_chat != policies.voice_text_chat;
                    self.policies.insert(session, Arc::clone(policies));
                    sidebar |= self.sidebar_pins.update(cx, |p, _| p.apply(delta));
                    // The composers follow the upload policy, the shared game
                    // whether the server shows one, the welcome bar its text.
                    if followed {
                        self.servers.update(cx, |_, cx| cx.notify());
                    }
                    if level != policies.notification_default {
                        self.notify_levels.update(cx, |_, cx| cx.notify());
                    }
                    // Embeds under messages follow the link-card switch.
                    if cards && holds {
                        for (key, w) in &self.windows {
                            w.update(cx, |w, _| w.redraw_all());
                            if !touched.contains(key) {
                                touched.push(*key);
                            }
                        }
                    }
                }
                DeltaKind::EmojiChanged { emoji } => {
                    self.emoji.insert(session, Arc::clone(emoji));
                    emoji_set = true;
                    // A shortcode in a message or a reaction turns into its
                    // picture, or back into text.
                    for (key, w) in &self.windows {
                        w.update(cx, |w, _| w.redraw_all());
                        if !touched.contains(key) {
                            touched.push(*key);
                        }
                    }
                }
                DeltaKind::StickersChanged { stickers } => {
                    self.stickers.insert(session, Arc::clone(stickers));
                    self.servers.update(cx, |_, cx| cx.notify());
                }
                DeltaKind::SidebarPinsChanged { .. } => {
                    sidebar |= self.sidebar_pins.update(cx, |p, _| p.apply(delta));
                }
                DeltaKind::ModerationChanged { .. } => {
                    self.moderation_signals.update(cx, |q, cx| {
                        if q.apply(delta) {
                            cx.notify();
                        }
                    });
                }
                DeltaKind::PinsChanged { channel } => {
                    self.pins.update(cx, |p, _| p.changed(session, *channel));
                    pins = true;
                }
                DeltaKind::SessionEnded => {
                    out.ended = true;
                    self.moderation_signals.update(cx, |q, _| q.apply(delta));
                    self.pins.update(cx, |p, _| p.session_ended(session));
                    sidebar |= self.sidebar_pins.update(cx, |p, _| p.apply(delta));
                    self.threads.update(cx, |t, cx| {
                        t.session_ended(session);
                        cx.notify();
                    });
                    self.policies.remove(&session);
                    self.emoji.remove(&session);
                    self.stickers.remove(&session);
                    self.channels.remove(&session);
                    voice |= self.rosters.remove(&session).is_some();
                    voice |= self.rooms.remove(&session).is_some();
                    calls |= self.calls.update(cx, |c, _| c.apply(delta));
                    self.voice.update(cx, |v, _| v.session_ended(session));
                    if holds {
                        self.held = None;
                        out.tree |= self.shown_tree.update(cx, |t, _| t.apply(delta));
                        out.members |= self.shown_members.update(cx, |m, _| m.apply(delta));
                    }
                    self.rest.remove(&session);
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                    out.dms |= self.direct.update(cx, |d, _| d.apply(delta));
                    out.requests |= self.requests.update(cx, |r, _| r.apply(delta));
                    out.blocks |= self.blocks.update(cx, |b, _| b.apply(delta));
                    for (key, w) in self.windows.iter().filter(|_| holds) {
                        if w.update(cx, |w, _| w.apply(delta)) && !touched.contains(key) {
                            touched.push(*key);
                        }
                    }
                }
                DeltaKind::MembersSnapshot { .. }
                | DeltaKind::MemberChanged { .. }
                | DeltaKind::MemberRemoved { .. }
                | DeltaKind::PresenceChanged { .. }
                | DeltaKind::RolesChanged { .. }
                | DeltaKind::TimeoutsChanged { .. } => {
                    if holds {
                        let changed = self.shown_members.update(cx, |m, _| m.apply_later(delta));
                        out.members |= changed;
                        voice |= changed;
                    } else {
                        // Regrouped when the server is shown.
                        let changed = self
                            .rest
                            .entry(session)
                            .or_default()
                            .members
                            .apply_later(delta);
                        // The call view names these people.
                        voice |= changed
                            && (self.voice.read(cx).place()).is_some_and(|p| p.0 == session);
                    }
                }
                DeltaKind::UnreadChanged { .. }
                | DeltaKind::TypingChanged { .. }
                | DeltaKind::SlowModeStarted { .. } => {
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                }
                DeltaKind::DmsChanged { .. } => {
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                    out.dms |= self.direct.update(cx, |d, _| d.apply(delta));
                }
                DeltaKind::DmRequestsChanged { .. } | DeltaKind::DmInboxChanged { .. } => {
                    out.requests |= self.requests.update(cx, |r, _| r.apply(delta));
                }
                DeltaKind::BlocksChanged { .. } => {
                    out.blocks |= self.blocks.update(cx, |b, _| b.apply(delta));
                    if holds {
                        self.fold_blocked(session, &mut touched, cx);
                    }
                }
                kind => {
                    if let Some(key) = kind.window().filter(|_| holds) {
                        let w = self.window(key, cx);
                        if w.update(cx, |w, _| w.apply(delta)) && !touched.contains(&key) {
                            touched.push(key);
                        }
                    }
                }
            }
        }
        if names {
            self.set_channel_names(session, cx);
        }
        if calls {
            self.check_failed_ring(cx);
            self.calls.update(cx, |_, cx| cx.notify());
        }
        if chat {
            self.call_grid.update(cx, |_, cx| cx.notify());
            self.refresh_chat_shown(cx);
        }
        if pins {
            self.pins.update(cx, |_, cx| cx.notify());
        }
        if sidebar {
            self.sidebar_pins.update(cx, |_, cx| cx.notify());
        }
        if voice {
            out.tree |= self.refresh_voice(cx);
            self.refresh_call(cx);
            self.refresh_call_grid(cx);
        }
        // The tree's observers index the names rows show, emoji included.
        if out.tree || emoji_set {
            self.shown_tree.update(cx, |_, cx| cx.notify());
        }
        if out.members {
            self.shown_members.update(cx, |m, cx| {
                m.regroup();
                cx.notify();
            });
        }
        if out.dms {
            self.direct.update(cx, |_, cx| cx.notify());
        }
        if out.requests {
            self.requests.update(cx, |_, cx| cx.notify());
        }
        if out.blocks {
            self.blocks.update(cx, |_, cx| cx.notify());
        }
        if (out.dms || out.activity) && !out.ended {
            self.observe_dms(session, cx);
        }
        if out.activity {
            self.activity.update(cx, |_, cx| cx.notify());
        }
        // A channel's own default level may have changed with its row.
        if (out.activity || names) && !out.ended {
            self.refresh_unread(session, cx);
        }
        for key in &touched {
            if let Some(w) = self.windows.get(key) {
                w.update(cx, |_, cx| cx.notify());
            }
        }
        out.windows = touched.len();
        if out.ended {
            self.remember_ended(session);
            if holds {
                self.windows.clear();
            }
            self.drafts.update(cx, |d, _| d.session_ended(session));
            self.close_tab(session, cx);
            (self.on_ended)(session);
        }
        out
    }
}

impl ViewModels {
    /// The user leaves `session`: its tab goes now. Ending it takes seconds
    /// when the server does not answer, and what is left goes with its
    /// barrier. A session the user is to come back from keeps its page until
    /// then.
    pub fn leave_server(&self, session: SessionId, cx: &mut App) {
        if !self.navigator.read(cx).comes_back_after(session) {
            self.close_tab(session, cx);
        }
    }

    fn close_tab(&self, session: SessionId, cx: &mut App) {
        self.servers.update(cx, |s, cx| {
            if s.session_ended(session) {
                cx.notify();
            }
        });
        let next = self.servers.read(cx).active().and_then(|e| e.session);
        self.navigator.update(cx, |n, cx| {
            let was_shown = n.session() == Some(session);
            let mut changed = n.session_ended(session);
            // Another server is still open: on with that one, unless the
            // user is on the way back to this one.
            if let Some(next) = next.filter(|_| was_shown && !n.is_wanted_on_connect()) {
                changed |= n.open_server(next);
            }
            if changed {
                cx.notify();
            }
        });
    }

    /// Checks `session`'s DM list against its tabs: a DM whose unread or
    /// mentions rose gets its tab back, a DM that left loses it.
    fn observe_dms(&mut self, session: SessionId, cx: &mut App) {
        let activity = self.activity.read(cx);
        let list: Vec<(ChannelId, u32)> = self
            .direct
            .read(cx)
            .entries(session)
            .iter()
            .map(|e| {
                let (unread, mentions) = activity.unread(session, e.id());
                (e.id(), unread.saturating_add(mentions))
            })
            .collect();
        self.navigator.update(cx, |n, cx| {
            if n.observe_dms(session, &list) {
                cx.notify();
            }
        });
    }

    /// Rebuilds the tree's voice participants from its session's roster,
    /// the member names and who speaks in the held call; a session with no
    /// roster has nobody in voice. Returns whether the tree changed (the
    /// caller notifies).
    fn refresh_voice(&mut self, cx: &mut App) -> bool {
        let Some(session) = self.shown_tree.read(cx).session() else {
            return false;
        };
        let people = match self.rosters.get(&session) {
            Some(roster) => {
                let members = self.shown_members.read(cx);
                let known = members.session() == Some(session);
                let name = |u: UserId| {
                    known
                        .then(|| members.members().iter().find(|m| m.user == u))
                        .flatten()
                        .map(|m| Arc::clone(&m.name))
                };
                let speaking = self.voice.read(cx).speaking(session);
                let mut people = roster.participants(name, &speaking);
                if known {
                    voice_doing::fill(&mut people, members.members());
                }
                let identity = self.voice.read(cx).identity(session);
                let me = self.me(session, cx);
                if let Some(here) = identity.channel().and_then(|c| people.get_mut(&c)) {
                    let playing = self.playing(session, cx);
                    let heard = self.call_grid.read(cx).hears_in(session);
                    for p in here {
                        p.music = playing.contains(&p.user);
                        p.heard = p.music && heard == Some(p.user);
                        p.shield = identity.shield(p.user, me);
                    }
                }
                people
            }
            None => HashMap::new(),
        };
        let rooms = self.rooms.get(&session).cloned().unwrap_or_default();
        self.shown_tree
            .update(cx, |t, _| t.set_voice(people) | t.set_voice_rooms(rooms))
    }

    /// Keeps `session`'s voice channel names and AFK channels for the panel.
    fn set_channel_names(&mut self, session: SessionId, cx: &mut App) {
        let Some(tree) = self.tree_of(session, cx) else {
            return;
        };
        let names: HashMap<ChannelId, Arc<str>> = tree
            .groups()
            .iter()
            .flat_map(|g| g.channels.iter())
            .filter(|c| c.kind == ChannelKind::Voice)
            .map(|c| (c.id, Arc::clone(&c.name)))
            .collect();
        let afk = tree
            .groups()
            .iter()
            .flat_map(|g| g.channels.iter())
            .filter(|c| c.kind == ChannelKind::Voice && c.voice.afk)
            .map(|c| c.id)
            .collect();
        self.voice.update(cx, |v, cx| {
            if v.set_channel_names(session, names) | v.set_afk_channels(session, afk) {
                cx.notify();
            }
        });
    }

    /// Takes a moderator's mute or deafen of the user, and who else is in
    /// the call, from the call's session roster.
    fn refresh_call(&mut self, cx: &mut App) {
        let moderation = self.moderation_now(cx);
        let place = self.voice.read(cx).view().place;
        let (me, (others, resyncs), sharing) = place
            .and_then(|(session, channel)| {
                let me = self.me(session, cx);
                let roster = self.rosters.get(&session)?;
                Some((me, roster.others(channel, me), roster.sharing(channel)))
            })
            .unwrap_or_default();
        self.voice.update(cx, |v, cx| {
            if v.set_moderation(moderation)
                | v.set_others(others, resyncs)
                | v.set_sharing(sharing, me)
            {
                cx.notify();
            }
        });
    }

    fn moderation_now(&self, cx: &App) -> Moderation {
        let CallStatus::Held { owner, .. } = self.voice.read(cx).status() else {
            return Moderation::default();
        };
        let Some(roster) = self.rosters.get(&owner.session_id) else {
            return Moderation::default();
        };
        self.me(owner.session_id, cx)
            .and_then(|me| roster.row(me))
            .filter(|r| r.channel_id == owner.channel)
            .map_or_else(Moderation::default, |r| Moderation {
                muted: r.server_muted,
                deafened: r.server_deafened,
            })
    }

    /// The user signed in on `session`.
    pub fn me(&self, session: SessionId, cx: &App) -> Option<UserId> {
        self.servers
            .read(cx)
            .entries()
            .iter()
            .find(|e| e.session == Some(session))
            .and_then(|e| e.user)
    }

    /// Takes the client's call status at `now`: the voice panel and the
    /// speaking rings follow it. The tree is rebuilt only when a ring
    /// changes.
    pub fn set_call_status(&mut self, status: CallStatus, now: Instant, cx: &mut App) {
        // The rings and shields of the channel tree.
        let marks = |m: &Self, cx: &App| {
            let voice = m.voice.read(cx);
            let of = |s| (voice.speaking(s), voice.identity(s), m.playing(s, cx));
            m.shown_tree.read(cx).session().map(of)
        };
        let before = marks(self, cx);
        if self.voice.update(cx, |v, _| v.set_status(status, now)) {
            self.voice.update(cx, |_, cx| cx.notify());
        }
        self.check_failed_ring(cx);
        if marks(self, cx) != before && self.refresh_voice(cx) {
            self.shown_tree.update(cx, |_, cx| cx.notify());
        }
        self.refresh_call(cx);
        self.refresh_call_grid(cx);
    }

    /// Who shares music in the held call when it is `session`'s, the user too.
    fn playing(&self, session: SessionId, cx: &App) -> Vec<UserId> {
        let voice = self.voice.read(cx);
        let mut playing = voice.music_sharers(session);
        if voice.music() == SoundShareState::On && voice.place().is_some_and(|p| p.0 == session) {
            playing.extend(self.me(session, cx));
        }
        playing
    }

    /// Whether the call of `channel` on `session` has a text chat: a DM's
    /// always, a voice channel's by its own setting or the server's.
    pub fn voice_chat_on(&self, session: SessionId, channel: ChannelId, cx: &App) -> bool {
        if self.direct.read(cx).is_dm(session, channel) {
            return true;
        }
        let row = self.channel(session, channel);
        row.is_some_and(|c| voice_chat_on(c, &self.policies(session)))
    }

    /// Takes who is in the call, and what of them, into the call view. The
    /// user's own camera and microphone are as this client has them: the
    /// server's row comes later.
    fn refresh_call_grid(&self, cx: &mut App) {
        let voice = self.voice.read(cx);
        let place = voice.place();
        let own_camera = voice.camera() != CameraState::Off;
        let people = place.map_or_else(Vec::new, |(session, channel)| {
            let me = self.me(session, cx);
            let speaking = voice.speaking(session);
            let playing = self.playing(session, cx);
            let (controls, moderation) = (voice.controls(), voice.moderation());
            let members = self.members_of(session, cx).map(MemberList::members);
            let name = |u: UserId| members?.iter().find(|m| m.user == u);
            let roster = self.rosters.get(&session);
            let rows = roster.map(|r| r.rows_in(channel)).unwrap_or_default();
            rows.into_iter()
                .map(|r| {
                    let own = me == Some(r.user_id);
                    CallPerson {
                        user: r.user_id,
                        name: name(r.user_id).map_or_else(|| Arc::from(""), |m| m.name.clone()),
                        avatar: name(r.user_id).and_then(|m| m.row.avatar.clone()),
                        me: own,
                        speaking: speaking.contains(&r.user_id),
                        muted: if own {
                            controls.muted() || moderation.muted
                        } else {
                            r.muted || r.server_muted
                        },
                        deafened: if own {
                            controls.deafened() || moderation.deafened
                        } else {
                            r.deafened || r.server_deafened
                        },
                        camera: if own { own_camera } else { r.camera },
                        live: r.screenshare,
                        music: playing.contains(&r.user_id),
                    }
                })
                .collect()
        });
        let others = voice.others_watching();
        let was = self.call_grid.read(cx).place();
        let ended = self.call_grid.update(cx, |g, cx| {
            let before = g.endings();
            if g.set_people(place, people) | g.set_others(others) {
                cx.notify();
            }
            before + 1..=g.endings()
        });
        for number in ended {
            ended::let_go(self.call_grid.downgrade(), number, cx);
        }
        if was != place {
            self.follow_call(was, place, cx);
        }
        self.refresh_chat_shown(cx);
    }

    /// Whether the main pane shows a chat now: always, but beside a call
    /// only where the server gives the channel one and the user wants it.
    pub fn chat_shown(&self, cx: &App) -> bool {
        let Some((session, channel)) = self.voice.read(cx).place() else {
            return true;
        };
        !self.call_open(cx)
            || (self.call_grid.read(cx).choices().chat && self.voice_chat_on(session, channel, cx))
    }

    /// Nothing is being read in a chat that does not show.
    pub fn refresh_chat_shown(&self, cx: &mut App) {
        let hidden = !self.chat_shown(cx);
        self.navigator.update(cx, |n, cx| {
            if n.set_chat_hidden(hidden) {
                cx.notify();
            }
        });
    }

    /// Sets the View menu's choices, as the settings have them.
    pub fn set_call_choices(&self, choices: CallViewChoices, cx: &mut App) {
        self.call_grid.update(cx, |g, cx| {
            if g.set_choices(choices) {
                cx.notify();
            }
        });
        self.refresh_chat_shown(cx);
    }

    /// The call went from one channel to another, or ended, while the main
    /// pane showed it: the pane goes with it. A call that ended leaves the
    /// channel's chat, when it has one.
    fn follow_call(
        &self,
        was: Option<(SessionId, ChannelId)>,
        now: Option<(SessionId, ChannelId)>,
        cx: &mut App,
    ) {
        let Some((session, channel)) = was else {
            return;
        };
        if self.direct.read(cx).is_dm(session, channel) {
            return; // The pane shows the conversation, call or not.
        }
        let chat = self.voice_chat_on(session, channel, cx);
        self.navigator.update(cx, |n, cx| {
            if n.session() != Some(session) && !chat {
                n.call_ended_elsewhere(session, channel);
            }
            if n.session() != Some(session) || n.main_channel() != Some(channel) {
                return;
            }
            let changed = match now {
                Some((s, next)) if s == session => n.move_call_view(session, next),
                _ if chat => false,
                _ => n.leave_call_view(),
            };
            if changed {
                cx.notify();
            }
        });
    }

    /// Moves the whole call to a window of its own, or back into the main
    /// pane. Meanwhile the pane has the channel's chat, or the channel from
    /// before when there is none.
    pub fn pop_out_call(&self, out: bool, cx: &mut App) {
        let shown = self.call_open(cx);
        if !self.call_grid.update(cx, |g, _| g.set_out(out)) {
            return;
        }
        if out && shown {
            let place = self.voice.read(cx).place();
            self.follow_call(place, None, cx);
        } else if !out {
            self.open_call(cx);
        }
        self.refresh_chat_shown(cx);
        self.call_grid.update(cx, |_, cx| cx.notify());
    }

    /// The call's window was closed: the call goes back to the main pane,
    /// which opens it only while its server is the one on screen.
    pub fn call_window_closed(&self, cx: &mut App) {
        let here = self.voice.read(cx).place().map(|(s, _)| s);
        if here == self.navigator.read(cx).session() {
            self.pop_out_call(false, cx);
        } else if self.call_grid.update(cx, |g, _| g.set_out(false)) {
            self.refresh_chat_shown(cx);
            self.call_grid.update(cx, |_, cx| cx.notify());
        }
    }

    /// Opens the call in the main pane, or brings its own window to the
    /// front. Does nothing without one.
    pub fn open_call(&self, cx: &mut App) {
        let Some((session, channel)) = self.voice.read(cx).place() else {
            return;
        };
        if self.call_grid.read(cx).out() {
            self.call_grid.update(cx, |g, cx| {
                g.raise();
                cx.notify();
            });
            // Only its chat is left to show here.
            if !self.voice_chat_on(session, channel, cx) {
                return;
            }
        }
        self.navigator.update(cx, |n, cx| {
            if n.open_channel(session, channel) {
                cx.notify();
            }
        });
    }

    /// Whether the main pane shows the call. One of a DM does so only while
    /// somebody shows video or shares music: without, the DM's own call panel
    /// has it (UI-63).
    pub fn call_open(&self, cx: &App) -> bool {
        let n = self.navigator.read(cx);
        let Some((session, channel)) = n.session().zip(n.main_channel()) else {
            return false;
        };
        let grid = self.call_grid.read(cx);
        !grid.out()
            && self.voice.read(cx).place() == Some((session, channel))
            && (grid.anything_shared() || !self.direct.read(cx).is_dm(session, channel))
    }

    /// Forgets a ring that never went out once the user left that call or
    /// somebody came.
    fn check_failed_ring(&self, cx: &mut App) {
        let Some((session, dm)) = self.calls.read(cx).failed() else {
            return;
        };
        let alone = matches!(
            self.dm_call(session, dm, cx),
            DmCallView::Unanswered(_) | DmCallView::Outgoing { .. }
        );
        if !alone {
            self.calls.update(cx, |c, _| c.forget_failed());
        }
    }

    /// What the DM `channel` of `session` shows of its call.
    pub fn dm_call(&self, session: SessionId, channel: ChannelId, cx: &App) -> DmCallView {
        let direct = self.direct.read(cx);
        let Some(dm) = direct.entry(session, channel) else {
            return DmCallView::None;
        };
        self.calls.read(cx).view(
            session,
            &dm.row,
            self.me(session, cx),
            self.rosters.get(&session),
            self.voice.read(cx).status(),
        )
    }

    /// `user`'s row in the voice channels of `session`.
    pub fn voice_row(
        &self,
        session: SessionId,
        user: UserId,
    ) -> Option<&owncord_client::types::VoiceStateRow> {
        self.rosters.get(&session)?.row(user)
    }

    /// The username of `user` on `session`'s server: unique there, unlike
    /// a nickname, which can be anybody's.
    pub fn username(&self, session: SessionId, user: UserId, cx: &App) -> Option<Arc<str>> {
        let member = self
            .members_of(session, cx)
            .and_then(|l| l.members().iter().find(|m| m.user == user))
            .map(|m| Arc::clone(&m.row.username));
        member.or_else(|| {
            self.direct
                .read(cx)
                .entries(session)
                .iter()
                .flat_map(|e| e.row.peers.iter())
                .find(|p| p.id == user)
                .map(|p| Arc::clone(&p.username))
        })
    }

    /// The Room Info block: the voice channel the user is in, while the tree
    /// shows its server.
    pub fn room_info(&self, cx: &App) -> Option<RoomInfo> {
        let voice = self.voice.read(cx);
        let session = voice.place()?.0;
        let roster = self.rosters.get(&session)?;
        room_info(
            self.shown_tree.read(cx),
            roster,
            voice,
            self.me(session, cx),
        )
    }

    /// What the user may do to `user` in the voice channel they are in on
    /// the server whose tree shows.
    pub fn voice_moderation(&self, user: UserId, cx: &App) -> VoiceModeration {
        let tree = self.shown_tree.read(cx);
        tree.session()
            .and_then(|s| self.rosters.get(&s))
            .and_then(|r| r.row(user))
            .map(|row| voice_moderation(tree, row))
            .unwrap_or_default()
    }

    /// A moderator's mute or deafen of the user in the held call, from the
    /// server's row.
    pub fn moderation(&self, cx: &App) -> Moderation {
        self.voice.read(cx).moderation()
    }

    /// The user bar's mic button at `now`: the controls to send, in order.
    /// A press over the toggle budget, or on a microphone that is not the
    /// user's to open, does nothing.
    pub fn toggle_mute(&mut self, now: Instant, cx: &mut App) -> Vec<VoiceControl> {
        let out = self.voice.update(cx, |v, cx| {
            let moderation = v.moderation();
            if v.own_mic().locked() || !v.allow_toggle(now) {
                return Vec::new();
            }
            let out = v.controls_mut().toggle_mute(moderation);
            cx.notify();
            out
        });
        self.refresh_call_grid(cx);
        out
    }

    /// The user bar's deafen button at `now`: the controls to send, in
    /// order. A press over the toggle budget does nothing.
    pub fn toggle_deafen(&mut self, now: Instant, cx: &mut App) -> Vec<VoiceControl> {
        let out = self.voice.update(cx, |v, cx| {
            let moderation = v.moderation();
            if moderation.deafened || !v.allow_toggle(now) {
                return Vec::new();
            }
            let out = v.controls_mut().toggle_deafen(moderation);
            cx.notify();
            out
        });
        self.refresh_call_grid(cx);
        out
    }
}

/// Starts the event pump: waits for wakes from the client's accumulator and
/// applies whole groups to `models` in budgeted turns (section 3.2). The
/// returned task owns the loop; dropping it stops the pump.
///
/// `after_turn` runs in the same `cx.update`, right after each turn's
/// groups were applied, so what it reads from the view models already holds
/// that turn's deltas. It also runs on a turn that applied nothing (a wake
/// from another source sharing the same [`Wake`]).
pub fn start_pump(
    models: &Entity<ViewModels>,
    deltas: Arc<SharedAccumulator>,
    wake: Arc<Wake>,
    mut after_turn: impl FnMut(&mut App) + 'static,
    cx: &mut App,
) -> Task<()> {
    let weak: WeakEntity<ViewModels> = models.downgrade();
    let pump = EventPump::new(
        Arc::new(AccumulatorSource(deltas)),
        wake,
        PumpBudget::default(),
    );
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        pump.run(
            |p| {
                let Some(models) = weak.upgrade() else {
                    return false;
                };
                cx.update(|cx| {
                    models.update(cx, |m, cx| {
                        p.turn(|g| {
                            m.apply_group(g, cx);
                        });
                    });
                    after_turn(cx);
                });
                true
            },
            move |d: Duration| executor.timer(d),
        )
        .await;
    })
}
