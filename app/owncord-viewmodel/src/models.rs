//! `ViewModels`: the entities the screens read, how they are made and how they
//! follow each other. Delta groups from the event pump reach them through
//! `apply`, which notifies only the entities that changed (section 4.7: chatty
//! data never wakes the message list).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, Subscription};
use jiff::tz::TimeZone;
use owncord_client::types::{
    ChannelRow, EmojiRow, ServerPolicies, SessionId, StickerRow, VoiceRoom, WindowKey,
};

use crate::call::dm_calls::DmCalls;
use crate::call::grid::CallGrid;
use crate::call::held::VoiceCall;
use crate::call::roster::VoiceRoster;
use crate::channels::activity::Activity;
use crate::channels::notify_levels::NotifyLevels;
use crate::channels::sidebar_pins::SidebarPins;
use crate::channels::tree::ChannelTree;
use crate::conversation::composer_draft::ComposerDrafts;
use crate::conversation::emoji_catalog::RecentEmoji;
use crate::conversation::pins::PinChanges;
use crate::conversation::places::Places;
use crate::conversation::threads::ThreadList;
use crate::conversation::window::MessageWindow;
use crate::direct::messages::DirectMessages;
use crate::direct::requests::DmRequests;
use crate::forums::view::ForumChoices;
use crate::navigator::Navigator;
use crate::people::blocks::Blocks;
use crate::people::members::MemberList;
use crate::people::moderation::ModerationSignals;
use crate::servers::layout::Layout;
use crate::servers::list::ServerList;
use crate::time::formats::TimeFormats;

mod apply;
mod audience;
mod call;
mod channels_of_calls;
mod dm_call;
mod ended;
mod levels;
mod on_screen;
mod own_name;
mod participants;
mod people;
mod policies;
mod pump;
mod servers;
mod show_person;
mod shown;
mod windows;
mod zone;

pub use audience::Audience;
pub use dm_call::DmPane;
pub use ended::ENDED_COVER;
pub use pump::start_pump;

/// Most ended sessions remembered (their late groups are dropped). Session
/// ids only grow, so older ones are covered by [`ViewModels::floor`].
const ENDED_KEPT: usize = 64;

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
    /// Where the reader left each conversation (no observers).
    pub places: Entity<Places>,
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
    /// What every live session has, shown or not.
    kept: HashMap<SessionId, Kept>,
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

/// What a session has, on screen or not. It goes with the session.
#[derive(Debug, Default)]
struct Kept {
    /// Who is in which voice channel; `None` until the server told.
    roster: Option<VoiceRoster>,
    /// The running session of each voice channel in use.
    rooms: Arc<[VoiceRoom]>,
    /// The channels: the tree holds only those of the session on screen.
    channels: Arc<[Arc<ChannelRow>]>,
    /// The server's policies (link cards, upload limits); `None` until they
    /// are known.
    policies: Option<Arc<ServerPolicies>>,
    /// The custom emoji; `None` until they are read.
    emoji: Option<Arc<[Arc<EmojiRow>]>>,
    stickers: Arc<[Arc<StickerRow>]>,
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
    /// Creates the entities. Times are shown in `tz` until
    /// [`Self::set_tz`].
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
            places: cx.new(|_| Places::default()),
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
            kept: HashMap::new(),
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

    /// `session` has its server tab now: what its first deltas left out
    /// because they came before the tab, and the DM tabs its server had.
    pub fn signed_in(&self, session: SessionId, cx: &mut App) {
        self.refresh_unread(session, cx);
        self.follow_own_name(session, cx);
        self.follow_ready(session, cx);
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
            let hidden = !nav.members_wanted();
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
}
