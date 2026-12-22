//! When to notify: the alert policy of one session (design note
//! `docs/architecture-notes/platform.md` section 5, D-44).
//!
//! Ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/notifications/notifications.ts`,
//! `Client/src/features/channels/wsHandlers.ts` (`handleMentionCount`,
//! `handleChannelActivity`), `Client/src/features/channels/wsMentionAlerts.ts`
//! and, for the text, `Client/src/lib/notificationDelivery.ts`.
//!
//! The policy is pure: a frame, a read-only [`AlertView`] of the session and
//! the time go in; an [`Alert`] (popup, flash, chime) is planned and comes
//! out. Nothing is delivered here, and nothing reads a clock or sleeps:
//! pending mention rises come due through [`AlertPolicy::poll`].

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use owncord_proto::payloads::ChatMessage;
use owncord_proto::{ChannelId, MessageId, RoleId, SessionId, UserId};
use owncord_text::RichText;

use crate::platform::{Notice, NoticeDraft, NoticePlace, NoticeTarget, NoticeWords, plain_body};

/// How long a `mention_count` rise waits for an activity entry that carries
/// the mention, and how long an entry that came first waits for its rise.
pub const MENTION_GRACE: Duration = Duration::from_secs(3);
/// Messages this soon after the last alert for a channel fold into it.
pub const COALESCE: Duration = Duration::from_secs(5);
/// Most channels each state map tracks; the oldest entry goes first.
const MAX_TRACKED: usize = 1024;
/// Most unmatched mention entries kept for one channel.
const MAX_CREDITS: usize = 64;

/// How much a channel may interrupt, quietest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Nothing, a mention included.
    Nothing,
    /// Mentions only.
    Mentions,
    /// Every message.
    All,
}

impl Level {
    /// Every level, in the order Settings and the menus show them.
    pub const CHOICES: [Self; 3] = [Self::All, Self::Mentions, Self::Nothing];

    /// The value the settings and the saved choices use.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Mentions => "mentions",
            Self::Nothing => "nothing",
        }
    }

    /// The level a saved value names.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::CHOICES.into_iter().find(|l| l.as_str() == value)
    }
}

/// What the client knows about a channel id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceInfo {
    /// A server channel (name without `#`).
    Channel {
        /// The channel's name.
        name: String,
    },
    /// A direct message conversation.
    Dm {
        /// The conversation's shown name.
        name: String,
    },
    /// A followed thread; it notifies as its parent does.
    Thread {
        /// The parent channel.
        parent: ChannelId,
        /// The parent's name (without `#`).
        parent_name: String,
        /// The thread's name.
        name: String,
        /// The reader has the thread open.
        watching: bool,
    },
}

/// The reader's notification preferences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertPrefs {
    /// Show popups.
    pub desktop_notifications: bool,
    /// Flash the taskbar.
    pub flash_taskbar: bool,
    /// The mention chime's switch.
    pub mention_sound: bool,
    /// The plain message chime's switch.
    pub message_sound: bool,
    /// Drop alerts only `@everyone`/`@here` caused.
    pub suppress_everyone: bool,
}

impl Default for AlertPrefs {
    /// The current client's defaults.
    fn default() -> Self {
        Self {
            desktop_notifications: true,
            flash_taskbar: true,
            mention_sound: true,
            message_sound: true,
            suppress_everyone: false,
        }
    }
}

/// A read-only view of the session, asked at the moment of each decision.
pub trait AlertView {
    /// The signed-in user.
    fn me(&self) -> UserId;
    /// Whether the signed-in user holds `role`.
    fn has_role(&self, role: RoleId) -> bool;
    /// What `channel` is; `None` for an id the client does not know.
    fn place(&self, channel: ChannelId) -> Option<PlaceInfo>;
    /// Whether the reader blocked `user`.
    fn blocked(&self, user: UserId) -> bool;
    /// The name shown for `user`, if known.
    fn user_name(&self, user: UserId) -> Option<String>;
    /// The notification level of a channel (never a thread: its parent).
    fn level(&self, channel: ChannelId) -> Level;
    /// Whether a channel is muted.
    fn muted(&self, channel: ChannelId) -> bool;
    /// The preferences.
    fn prefs(&self) -> AlertPrefs;
    /// Do Not Disturb is on.
    fn dnd(&self) -> bool;
    /// The app window has focus.
    fn window_focused(&self) -> bool;
    /// The channel the main pane shows.
    fn main_channel(&self) -> Option<ChannelId>;
    /// The main pane shows the newest messages (not a jump into history).
    fn main_at_live_tail(&self) -> bool;
    /// The DM open in the popup, and whether its newest messages are in view.
    fn dm_popup(&self) -> Option<(ChannelId, bool)>;
    /// The newest message of `channel` the reader has read or the client has
    /// loaded: the larger of the unread pointer and the newest loaded row.
    fn watermark(&self, channel: ChannelId) -> Option<MessageId>;
    /// Streamer mode is active now.
    fn streamer_mode(&self) -> bool;
    /// The server key, as a notice target names it.
    fn server_key(&self) -> Arc<str>;
    /// This sign-in.
    fn session(&self) -> SessionId;
    /// The server's name when more than one server is signed in.
    fn server_label(&self) -> Option<String>;
}

/// One `channel_activity` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivityEntry {
    /// The channel (or followed thread).
    pub channel: ChannelId,
    /// The new message.
    pub message: MessageId,
    /// Its author, when the frame names one.
    pub author: Option<UserId>,
    /// The reader is mentioned.
    pub mentions_you: bool,
    /// `@everyone` or `@here` was used.
    pub mentions_everyone: bool,
}

/// The sound a chime plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chime {
    /// A mention's.
    Mention,
    /// A plain message's.
    Message,
}

/// What to do for one decision: each part is planned, none is delivered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    /// The popup to show.
    pub popup: Option<Notice>,
    /// Flash the taskbar.
    pub flash: bool,
    /// The chime to play.
    pub chime: Option<Chime>,
}

/// The per-session alert state: coalescing times and pending mention rises.
#[derive(Debug, Default)]
pub struct AlertPolicy {
    last_alert: HashMap<ChannelId, Instant>,
    pending: HashMap<ChannelId, Pending>,
    credits: HashMap<ChannelId, Vec<Instant>>,
}

/// Rises of a channel's mention total still waiting for an activity entry.
#[derive(Debug, Clone, Copy)]
struct Pending {
    owed: u32,
    due: Instant,
}

/// The facts of one channel that every gate reads.
struct Subject {
    /// Whose level, mute and name apply: a thread's parent, else itself.
    authority: ChannelId,
    is_dm: bool,
    /// The reader is looking at it: no alert at all.
    viewing: bool,
    /// The app is focused on something else: chime only.
    elsewhere: bool,
}

/// What the popup, flash and chime may do for one alert.
struct Plan {
    popup: bool,
    flash: bool,
    chime: Option<Chime>,
}

impl Plan {
    fn silent(&self) -> bool {
        !self.popup && !self.flash && self.chime.is_none()
    }
}

/// What a notice shows.
struct Shown<'a> {
    place: NoticePlace<'a>,
    author: Option<&'a str>,
    mentioned: bool,
    body: &'a str,
    attachments: usize,
    channel: ChannelId,
    message: Option<MessageId>,
}

fn subject(view: &dyn AlertView, channel: ChannelId, place: Option<&PlaceInfo>) -> Subject {
    // Where it is open, and whether its newest messages are in view there.
    let (authority, open, seen) = match place {
        Some(PlaceInfo::Thread {
            parent, watching, ..
        }) => (*parent, *watching, *watching),
        _ if view.main_channel() == Some(channel) => (channel, true, view.main_at_live_tail()),
        _ => match view.dm_popup() {
            Some((dm, at_live_tail)) if dm == channel => (channel, true, at_live_tail),
            _ => (channel, false, false),
        },
    };
    let focused = view.window_focused();
    Subject {
        authority,
        is_dm: matches!(place, Some(PlaceInfo::Dm { .. })),
        viewing: focused && seen,
        elsewhere: focused && !open,
    }
}

fn notice_place(place: Option<&PlaceInfo>, channel: ChannelId) -> NoticePlace<'_> {
    match place {
        Some(PlaceInfo::Channel { name }) => NoticePlace::Channel(name),
        Some(PlaceInfo::Dm { name }) => NoticePlace::Direct(name),
        Some(PlaceInfo::Thread {
            parent_name, name, ..
        }) => NoticePlace::Thread {
            channel: parent_name,
            thread: name,
        },
        None => NoticePlace::Unknown(channel),
    }
}

/// Whether the alert counts as a mention; `None` when "Suppress @everyone"
/// drops it (only an alert `@everyone` caused alone).
fn resolve_mention(prefs: &AlertPrefs, direct: bool, everyone: bool) -> Option<bool> {
    if prefs.suppress_everyone && everyone && !direct {
        return None;
    }
    Some(direct || everyone)
}

/// The level, then the mute: `nothing` silences everything, a mute does not
/// silence a mention, a DM passes every level.
fn channel_allows(
    view: &dyn AlertView,
    authority: ChannelId,
    mentioned: bool,
    is_dm: bool,
) -> bool {
    let level_ok = is_dm
        || match view.level(authority) {
            Level::All => true,
            Level::Mentions => mentioned,
            Level::Nothing => false,
        };
    level_ok && (mentioned || !view.muted(authority))
}

/// Do Not Disturb silences all three; focused elsewhere leaves the chime;
/// then each preference gates its own signal.
fn plan_alert(view: &dyn AlertView, elsewhere: bool, mentioned: bool) -> Plan {
    if view.dnd() {
        return Plan {
            popup: false,
            flash: false,
            chime: None,
        };
    }
    let prefs = view.prefs();
    let sound = if mentioned {
        prefs.mention_sound
    } else {
        prefs.message_sound
    };
    Plan {
        popup: !elsewhere && prefs.desktop_notifications,
        flash: !elsewhere && prefs.flash_taskbar,
        chime: sound.then_some(if mentioned {
            Chime::Mention
        } else {
            Chime::Message
        }),
    }
}

fn build_notice(view: &dyn AlertView, words: &NoticeWords, shown: &Shown<'_>) -> Notice {
    let label = view.server_label();
    let draft = NoticeDraft {
        place: shown.place,
        author: shown.author,
        mentioned: shown.mentioned,
        body: shown.body,
        attachments: shown.attachments,
        server_label: label.as_deref(),
        streamer: view.streamer_mode(),
    };
    let target = NoticeTarget {
        session: view.session(),
        server: view.server_key(),
        channel: shown.channel,
        message: shown.message,
    };
    words.notice(&draft, target)
}

/// Keeps `map` under [`MAX_TRACKED`]: drops entries older than `ttl`, then
/// the oldest by `stamp`, so a new entry fits.
fn make_room<V>(
    map: &mut HashMap<ChannelId, V>,
    ttl: Option<Duration>,
    now: Instant,
    stamp: impl Fn(&V) -> Option<Instant>,
) {
    if map.len() < MAX_TRACKED {
        return;
    }
    if let Some(ttl) = ttl {
        map.retain(|_, v| stamp(v).is_some_and(|at| now.saturating_duration_since(at) < ttl));
    }
    while map.len() >= MAX_TRACKED {
        let oldest = map
            .iter()
            .min_by_key(|(_, v)| stamp(v))
            .map(|(channel, _)| *channel);
        match oldest {
            Some(channel) => map.remove(&channel),
            None => break,
        };
    }
}

fn live(at: Instant, now: Instant) -> bool {
    now.saturating_duration_since(at) < MENTION_GRACE
}

impl AlertPolicy {
    /// An empty policy.
    pub fn new() -> Self {
        Self::default()
    }

    /// A live `chat_message` (never history or a replayed frame). `rich` is
    /// its parsed content.
    pub fn on_message(
        &mut self,
        msg: &ChatMessage,
        rich: &RichText,
        view: &dyn AlertView,
        words: &NoticeWords,
        now: Instant,
    ) -> Option<Alert> {
        if msg.kind.is_some() || msg.user.id == view.me() {
            return None;
        }
        let direct = msg.mentions.contains(&view.me())
            || msg.mention_roles.iter().any(|r| view.has_role(*r));
        // This message is what its mention count would announce.
        if direct || msg.mentions_everyone {
            self.match_entry(msg.channel_id, now);
        }
        if view.blocked(msg.user.id) {
            return None;
        }
        let place = view.place(msg.channel_id);
        let s = subject(view, msg.channel_id, place.as_ref());
        if s.viewing {
            return None;
        }
        let mentioned = resolve_mention(&view.prefs(), direct, msg.mentions_everyone)?;
        if !channel_allows(view, s.authority, mentioned, s.is_dm) {
            return None;
        }
        let plan = plan_alert(view, s.elsewhere, mentioned);
        // A thread reply folds and opens as its parent: its row is not in the
        // parent's list, so the click names no message.
        let in_thread = matches!(place, Some(PlaceInfo::Thread { .. }));
        if plan.silent() || self.coalesced(s.authority, mentioned, now) {
            return None;
        }
        let popup = plan.popup.then(|| {
            // A webhook message is owned by one hidden account: name it by
            // its byline. An imported message never arrives live.
            let author = match &msg.webhook_author {
                Some(hook) => words.webhook_author(&hook.name),
                None => view
                    .user_name(msg.user.id)
                    .or_else(|| msg.user.display_name.clone())
                    .unwrap_or_else(|| msg.user.username.clone()),
            };
            let body = plain_body(rich, &words.spoiler, &|id| view.user_name(id));
            let shown = Shown {
                place: notice_place(place.as_ref(), msg.channel_id),
                author: Some(&author),
                mentioned,
                body: &body,
                attachments: msg.attachments.len(),
                channel: s.authority,
                message: (!in_thread).then_some(msg.id),
            };
            build_notice(view, words, &shown)
        });
        Some(Alert {
            popup,
            flash: plan.flash,
            chime: plan.chime,
        })
    }

    /// One `channel_activity` entry: a message in a channel the reader is not
    /// looking at. The frame has no text, so the popup is a title only.
    pub fn on_activity(
        &mut self,
        entry: &ActivityEntry,
        view: &dyn AlertView,
        words: &NoticeWords,
        now: Instant,
    ) -> Option<Alert> {
        if view.main_channel() == Some(entry.channel) {
            return None;
        }
        let place = view.place(entry.channel)?;
        if matches!(place, PlaceInfo::Dm { .. })
            || view
                .watermark(entry.channel)
                .is_some_and(|w| entry.message <= w)
        {
            return None;
        }
        if entry.mentions_you || entry.mentions_everyone {
            self.match_entry(entry.channel, now);
        }
        self.activity_alert(entry, &place, view, words, now)
    }

    fn activity_alert(
        &mut self,
        entry: &ActivityEntry,
        place: &PlaceInfo,
        view: &dyn AlertView,
        words: &NoticeWords,
        now: Instant,
    ) -> Option<Alert> {
        if entry
            .author
            .is_some_and(|a| a == view.me() || view.blocked(a))
        {
            return None;
        }
        let mentioned =
            resolve_mention(&view.prefs(), entry.mentions_you, entry.mentions_everyone)?;
        let s = subject(view, entry.channel, Some(place));
        if s.viewing || !channel_allows(view, s.authority, mentioned, false) {
            return None;
        }
        let plan = plan_alert(view, s.elsewhere, mentioned);
        if plan.silent() || self.coalesced(entry.channel, mentioned, now) {
            return None;
        }
        let popup = plan.popup.then(|| {
            let author = entry.author.and_then(|a| view.user_name(a));
            let in_thread = matches!(place, PlaceInfo::Thread { .. });
            let shown = Shown {
                place: notice_place(Some(place), entry.channel),
                author: author.as_deref(),
                mentioned,
                body: "",
                attachments: 0,
                // A thread's message is not in its parent's list: open the parent.
                channel: s.authority,
                message: (!in_thread).then_some(entry.message),
            };
            build_notice(view, words, &shown)
        });
        Some(Alert {
            popup,
            flash: plan.flash,
            chime: plan.chime,
        })
    }

    /// A `mention_count` frame: `previous` is the total held before it. A
    /// rise waits [`MENTION_GRACE`] for an activity entry (see [`Self::poll`]);
    /// a lowered total takes back pending rises.
    pub fn on_mention_count(
        &mut self,
        channel: ChannelId,
        previous: u32,
        count: u32,
        view: &dyn AlertView,
        now: Instant,
    ) {
        if matches!(view.place(channel), None | Some(PlaceInfo::Dm { .. }))
            || view.main_channel() == Some(channel)
        {
            return;
        }
        if count > previous {
            self.defer(channel, count.saturating_sub(previous), now);
        } else {
            self.withdraw(channel, previous.saturating_sub(count));
        }
    }

    /// Alerts for the mention rises whose grace has run out, oldest first.
    pub fn poll(&mut self, view: &dyn AlertView, words: &NoticeWords, now: Instant) -> Vec<Alert> {
        let mut due: Vec<(Instant, ChannelId)> = self
            .pending
            .iter()
            .filter(|(_, p)| p.due <= now)
            .map(|(channel, p)| (p.due, *channel))
            .collect();
        due.sort_unstable();
        self.credits.retain(|_, list| {
            list.retain(|at| live(*at, now));
            !list.is_empty()
        });
        due.into_iter()
            .filter_map(|(_, channel)| {
                self.pending.remove(&channel);
                mention_alert(channel, view, words)
            })
            .collect()
    }

    /// When [`Self::poll`] next has something to do.
    pub fn next_due(&self) -> Option<Instant> {
        self.pending.values().map(|p| p.due).min()
    }

    /// Whether this message folds into a burst already announced for its
    /// channel. Otherwise records the alert; a mention always records.
    fn coalesced(&mut self, channel: ChannelId, mentioned: bool, now: Instant) -> bool {
        let folded = !mentioned
            && self
                .last_alert
                .get(&channel)
                .is_some_and(|last| now.saturating_duration_since(*last) < COALESCE);
        if !folded {
            if !self.last_alert.contains_key(&channel) {
                make_room(&mut self.last_alert, Some(COALESCE), now, |at| Some(*at));
            }
            self.last_alert.insert(channel, now);
        }
        folded
    }

    /// Alert for `rises` rises unless entries that came first announced them.
    fn defer(&mut self, channel: ChannelId, rises: u32, now: Instant) {
        let owed = rises.saturating_sub(self.take_credits(channel, rises, now));
        if owed == 0 {
            return;
        }
        if let Some(p) = self.pending.get_mut(&channel) {
            p.owed = p.owed.saturating_add(owed);
            return;
        }
        make_room(&mut self.pending, None, now, |p| Some(p.due));
        self.pending.insert(
            channel,
            Pending {
                owed,
                due: now + MENTION_GRACE,
            },
        );
    }

    /// Spends up to `rises` live credits; returns how many were spent.
    fn take_credits(&mut self, channel: ChannelId, rises: u32, now: Instant) -> u32 {
        let Some(list) = self.credits.get_mut(&channel) else {
            return 0;
        };
        list.retain(|at| live(*at, now));
        let used = list.len().min(usize::try_from(rises).unwrap_or(usize::MAX));
        list.drain(..used);
        if list.is_empty() {
            self.credits.remove(&channel);
        }
        u32::try_from(used).unwrap_or(rises)
    }

    /// Takes back `count` rises a lowered total reversed.
    fn withdraw(&mut self, channel: ChannelId, count: u32) {
        let Some(p) = self.pending.get_mut(&channel) else {
            return;
        };
        p.owed = p.owed.saturating_sub(count);
        if p.owed == 0 {
            self.pending.remove(&channel);
        }
    }

    /// A mention entry answers one pending rise, or one still to come.
    fn match_entry(&mut self, channel: ChannelId, now: Instant) {
        if let Some(p) = self.pending.get_mut(&channel) {
            p.owed = p.owed.saturating_sub(1);
            if p.owed == 0 {
                self.pending.remove(&channel);
            }
            return;
        }
        if !self.credits.contains_key(&channel) {
            make_room(&mut self.credits, Some(MENTION_GRACE), now, |l| {
                l.last().copied()
            });
        }
        let list = self.credits.entry(channel).or_default();
        list.retain(|at| live(*at, now));
        if list.len() >= MAX_CREDITS {
            list.remove(0);
        }
        list.push(now);
    }
}

/// The alert for a mention rise nobody announced: no author, no body, and
/// the click opens the channel. Never coalesced.
fn mention_alert(channel: ChannelId, view: &dyn AlertView, words: &NoticeWords) -> Option<Alert> {
    let place = view.place(channel);
    if matches!(place, Some(PlaceInfo::Dm { .. })) || view.prefs().suppress_everyone {
        return None;
    }
    let s = subject(view, channel, place.as_ref());
    if s.viewing || !channel_allows(view, s.authority, true, false) {
        return None;
    }
    let plan = plan_alert(view, s.elsewhere, true);
    if plan.silent() {
        return None;
    }
    let popup = plan.popup.then(|| {
        let shown = Shown {
            place: notice_place(place.as_ref(), channel),
            author: None,
            mentioned: true,
            body: "",
            attachments: 0,
            channel: s.authority,
            message: None,
        };
        build_notice(view, words, &shown)
    });
    Some(Alert {
        popup,
        flash: plan.flash,
        chime: plan.chime,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn ch(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }
    fn user(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }
    fn mid(n: i64) -> MessageId {
        MessageId::new(n).unwrap()
    }

    const ME: i64 = 1;
    const ANA: i64 = 2;
    const GENERAL: i64 = 10;
    const OTHER: i64 = 11;
    const DM: i64 = 20;
    const PARENT: i64 = 30;
    const THREAD: i64 = 31;

    struct View {
        roles: Vec<RoleId>,
        places: HashMap<ChannelId, PlaceInfo>,
        blocked: Vec<UserId>,
        levels: HashMap<ChannelId, Level>,
        muted: Vec<ChannelId>,
        prefs: AlertPrefs,
        dnd: bool,
        focused: bool,
        main: Option<ChannelId>,
        tail: bool,
        popup: Option<(ChannelId, bool)>,
        marks: HashMap<ChannelId, MessageId>,
        streamer: bool,
        label: Option<String>,
    }

    impl View {
        fn new() -> Self {
            let mut places = HashMap::new();
            let named = |name: &str| PlaceInfo::Channel { name: name.into() };
            places.insert(ch(GENERAL), named("general"));
            places.insert(ch(OTHER), named("other"));
            places.insert(ch(PARENT), named("dev"));
            places.insert(ch(DM), PlaceInfo::Dm { name: "Ana".into() });
            places.insert(ch(THREAD), thread(false));
            Self {
                roles: vec![],
                places,
                blocked: vec![],
                levels: HashMap::new(),
                muted: vec![],
                prefs: AlertPrefs::default(),
                dnd: false,
                focused: false,
                main: Some(ch(OTHER)),
                tail: true,
                popup: None,
                marks: HashMap::new(),
                streamer: false,
                label: None,
            }
        }
    }

    fn thread(watching: bool) -> PlaceInfo {
        PlaceInfo::Thread {
            parent: ch(PARENT),
            parent_name: "dev".into(),
            name: "plan".into(),
            watching,
        }
    }

    impl AlertView for View {
        fn me(&self) -> UserId {
            user(ME)
        }
        fn has_role(&self, role: RoleId) -> bool {
            self.roles.contains(&role)
        }
        fn place(&self, channel: ChannelId) -> Option<PlaceInfo> {
            self.places.get(&channel).cloned()
        }
        fn blocked(&self, u: UserId) -> bool {
            self.blocked.contains(&u)
        }
        fn user_name(&self, u: UserId) -> Option<String> {
            (u == user(ANA)).then(|| "Ana".to_owned())
        }
        fn level(&self, channel: ChannelId) -> Level {
            self.levels.get(&channel).copied().unwrap_or(Level::All)
        }
        fn muted(&self, channel: ChannelId) -> bool {
            self.muted.contains(&channel)
        }
        fn prefs(&self) -> AlertPrefs {
            self.prefs
        }
        fn dnd(&self) -> bool {
            self.dnd
        }
        fn window_focused(&self) -> bool {
            self.focused
        }
        fn main_channel(&self) -> Option<ChannelId> {
            self.main
        }
        fn main_at_live_tail(&self) -> bool {
            self.tail
        }
        fn dm_popup(&self) -> Option<(ChannelId, bool)> {
            self.popup
        }
        fn watermark(&self, channel: ChannelId) -> Option<MessageId> {
            self.marks.get(&channel).copied()
        }
        fn streamer_mode(&self) -> bool {
            self.streamer
        }
        fn server_key(&self) -> Arc<str> {
            "chat.example.org".into()
        }
        fn session(&self) -> SessionId {
            SessionId::new(1).unwrap()
        }
        fn server_label(&self) -> Option<String> {
            self.label.clone()
        }
    }

    fn message(channel: i64, id: i64, author: i64, content: &str) -> ChatMessage {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "channel_id": channel,
            "user": {"id": author, "username": "ana_u"},
            "content": content,
            "timestamp": "2026-01-01T00:00:00Z",
        }))
        .unwrap()
    }

    fn entry(channel: i64, id: i64) -> ActivityEntry {
        ActivityEntry {
            channel: ch(channel),
            message: mid(id),
            author: Some(user(ANA)),
            mentions_you: false,
            mentions_everyone: false,
        }
    }

    struct Rig {
        policy: AlertPolicy,
        view: View,
        words: NoticeWords,
        t0: Instant,
    }

    impl Rig {
        fn new() -> Self {
            Self {
                policy: AlertPolicy::new(),
                view: View::new(),
                words: NoticeWords::default(),
                t0: Instant::now(),
            }
        }
        fn at(&self, secs: u64) -> Instant {
            self.t0 + Duration::from_secs(secs)
        }
        fn msg(&mut self, m: &ChatMessage, secs: u64) -> Option<Alert> {
            let rich = owncord_text::parse(&m.content);
            self.policy
                .on_message(m, &rich, &self.view, &self.words, self.at(secs))
        }
        fn activity(&mut self, e: &ActivityEntry, secs: u64) -> Option<Alert> {
            self.policy
                .on_activity(e, &self.view, &self.words, self.at(secs))
        }
        fn rise(&mut self, channel: i64, previous: u32, count: u32, secs: u64) {
            self.policy
                .on_mention_count(ch(channel), previous, count, &self.view, self.at(secs));
        }
        fn poll(&mut self, secs: u64) -> Vec<Alert> {
            self.policy.poll(&self.view, &self.words, self.at(secs))
        }
    }

    fn title(alert: &Alert) -> &str {
        &alert.popup.as_ref().unwrap().title
    }

    #[test]
    fn a_plain_message_plans_popup_flash_and_chime() {
        let mut r = Rig::new();
        let a = r
            .msg(&message(GENERAL, 5, ANA, "hello ||secret||"), 0)
            .unwrap();
        let popup = a.popup.as_ref().unwrap();
        assert_eq!(popup.title, "Ana in #general");
        assert_eq!(popup.body, "hello Spoiler");
        assert_eq!(popup.target.message, Some(mid(5)));
        assert!(a.flash);
        assert_eq!(a.chime, Some(Chime::Message));
    }

    #[test]
    fn a_webhook_message_is_named_by_its_byline() {
        let mut r = Rig::new();
        let mut m = message(GENERAL, 5, ANA, "deployed");
        m.webhook_author = serde_json::from_value(serde_json::json!({"name": "CI"})).ok();
        let a = r.msg(&m, 0).unwrap();
        assert_eq!(title(&a), "CI (BOT) in #general");
    }

    #[test]
    fn own_blocked_and_server_row_senders_never_alert() {
        let mut r = Rig::new();
        assert!(r.msg(&message(GENERAL, 5, ME, "mine"), 0).is_none());
        r.view.blocked.push(user(ANA));
        assert!(r.msg(&message(GENERAL, 6, ANA, "blocked"), 1).is_none());
        r.view.blocked.clear();
        let mut row = message(GENERAL, 7, ANA, "call");
        row.kind = Some(owncord_proto::payloads::MessageKind::Known(
            owncord_proto::ChatMessageKind::PinAdd,
        ));
        assert!(r.msg(&row, 2).is_none());
        row.kind = Some(owncord_proto::payloads::MessageKind::Unknown);
        assert!(r.msg(&row, 2).is_none(), "a newer server's row kind");
        let mut e = entry(GENERAL, 8);
        e.author = Some(user(ME));
        assert!(r.activity(&e, 3).is_none());
    }

    #[test]
    fn suppress_everyone_drops_everyone_only_but_a_direct_mention_passes() {
        let mut r = Rig::new();
        r.view.prefs.suppress_everyone = true;
        let mut everyone = message(GENERAL, 5, ANA, "@everyone hi");
        everyone.mentions_everyone = true;
        assert!(r.msg(&everyone, 0).is_none());
        let mut both = message(GENERAL, 6, ANA, "@everyone <@1>");
        both.mentions_everyone = true;
        both.mentions = vec![user(ME)];
        let a = r.msg(&both, 1).unwrap();
        assert_eq!(title(&a), "Ana mentioned you in #general");
        assert_eq!(a.chime, Some(Chime::Mention));
        let mut e = entry(GENERAL, 9);
        e.mentions_everyone = true;
        assert!(r.activity(&e, 20).is_none());
    }

    #[test]
    fn a_mention_in_a_covered_chat_is_announced_once() {
        let mut r = Rig::new();
        r.view.main = None;
        let mut m = message(GENERAL, 5, ANA, "<@1>");
        m.mentions = vec![user(ME)];
        assert!(r.msg(&m, 0).is_some());
        r.rise(GENERAL, 0, 1, 1);
        assert!(r.poll(10).is_empty(), "the rise after its message");
        r.rise(GENERAL, 1, 2, 20);
        m.id = mid(6);
        assert!(r.msg(&m, 21).is_some());
        assert!(r.poll(30).is_empty(), "the rise before its message");
    }

    #[test]
    fn a_held_role_is_a_direct_mention() {
        let mut r = Rig::new();
        r.view.roles.push(RoleId::new(7).unwrap());
        r.view.levels.insert(ch(GENERAL), Level::Mentions);
        let mut m = message(GENERAL, 5, ANA, "role ping");
        assert!(r.msg(&m, 0).is_none());
        m.mention_roles = vec![RoleId::new(7).unwrap()];
        assert!(r.msg(&m, 1).is_some());
    }

    #[test]
    fn viewing_is_silent_and_focused_elsewhere_only_chimes() {
        let mut r = Rig::new();
        r.view.focused = true;
        r.view.main = Some(ch(GENERAL));
        assert!(r.msg(&message(GENERAL, 5, ANA, "seen"), 0).is_none());
        let a = r.msg(&message(OTHER, 6, ANA, "elsewhere"), 1).unwrap();
        assert!(a.popup.is_none() && !a.flash);
        assert_eq!(a.chime, Some(Chime::Message));
        r.view.focused = false;
        assert!(
            r.msg(&message(GENERAL, 7, ANA, "unfocused"), 10)
                .unwrap()
                .popup
                .is_some()
        );
    }

    #[test]
    fn a_dm_read_in_the_popup_is_silent_until_it_is_scrolled_up() {
        let mut r = Rig::new();
        r.view.focused = true;
        r.view.popup = Some((ch(DM), true));
        assert!(r.msg(&message(DM, 5, ANA, "seen"), 0).is_none());
        r.view.popup = Some((ch(DM), false));
        let a = r.msg(&message(DM, 6, ANA, "below"), 5).unwrap();
        assert!(a.popup.is_some());
        r.view.popup = None;
        let a = r.msg(&message(DM, 7, ANA, "closed"), 10).unwrap();
        assert!(a.popup.is_none() && a.chime.is_some());
    }

    #[test]
    fn a_main_pane_off_the_live_tail_still_alerts() {
        let mut r = Rig::new();
        r.view.focused = true;
        r.view.main = Some(ch(GENERAL));
        r.view.tail = false;
        let a = r.msg(&message(GENERAL, 5, ANA, "new"), 0).unwrap();
        assert!(a.popup.is_some() && a.flash);
    }

    #[test]
    fn level_and_mute_gate_in_order() {
        let mut r = Rig::new();
        r.view.levels.insert(ch(GENERAL), Level::Mentions);
        assert!(r.msg(&message(GENERAL, 5, ANA, "plain"), 0).is_none());
        let mut mention = message(GENERAL, 6, ANA, "<@1>");
        mention.mentions = vec![user(ME)];
        assert!(r.msg(&mention, 1).is_some());
        r.view.muted.push(ch(GENERAL));
        r.view.levels.insert(ch(GENERAL), Level::All);
        assert!(r.msg(&message(GENERAL, 7, ANA, "muted"), 10).is_none());
        assert!(r.msg(&mention, 11).is_some(), "a mention passes the mute");
        r.view.levels.insert(ch(GENERAL), Level::Nothing);
        assert!(r.msg(&mention, 20).is_none(), "nothing silences a mention");
        r.view.levels.insert(ch(DM), Level::Mentions);
        let a = r.msg(&message(DM, 8, ANA, "dm"), 30).unwrap();
        assert_eq!(title(&a), "Ana in Ana");
    }

    #[test]
    fn do_not_disturb_silences_a_mention_too() {
        let mut r = Rig::new();
        r.view.dnd = true;
        let mut mention = message(GENERAL, 5, ANA, "<@1>");
        mention.mentions = vec![user(ME)];
        assert!(r.msg(&mention, 0).is_none());
        let mut e = entry(GENERAL, 6);
        e.mentions_you = true;
        assert!(r.activity(&e, 1).is_none());
        r.rise(GENERAL, 0, 1, 2);
        assert!(r.poll(10).is_empty());
    }

    #[test]
    fn each_preference_gates_its_own_signal() {
        let mut r = Rig::new();
        r.view.prefs.desktop_notifications = false;
        r.view.prefs.flash_taskbar = false;
        r.view.prefs.message_sound = false;
        assert!(r.msg(&message(GENERAL, 5, ANA, "none"), 0).is_none());
        r.view.prefs.message_sound = true;
        r.view.prefs.mention_sound = false;
        let mut mention = message(GENERAL, 6, ANA, "<@1>");
        mention.mentions = vec![user(ME)];
        assert!(r.msg(&mention, 10).is_none());
        let a = r.msg(&message(GENERAL, 7, ANA, "chime"), 20).unwrap();
        assert_eq!(
            (a.popup, a.flash, a.chime),
            (None, false, Some(Chime::Message))
        );
    }

    #[test]
    fn a_burst_is_one_alert_and_a_mention_bypasses_and_restarts_the_window() {
        let mut r = Rig::new();
        assert!(r.msg(&message(GENERAL, 1, ANA, "a"), 0).is_some());
        assert!(r.msg(&message(GENERAL, 2, ANA, "b"), 4).is_none());
        assert!(r.msg(&message(OTHER, 3, ANA, "other channel"), 4).is_some());
        let mut mention = message(GENERAL, 4, ANA, "<@1>");
        mention.mentions = vec![user(ME)];
        assert!(r.msg(&mention, 4).is_some(), "a mention is never folded");
        assert!(
            r.msg(&message(GENERAL, 5, ANA, "c"), 8).is_none(),
            "5 s from the mention"
        );
        assert!(r.msg(&message(GENERAL, 6, ANA, "d"), 9).is_some());
    }

    #[test]
    fn activity_skips_main_unknown_dm_and_read_rows() {
        let mut r = Rig::new();
        assert!(
            r.activity(&entry(OTHER, 5), 0).is_none(),
            "main pane's channel"
        );
        assert!(r.activity(&entry(99, 5), 0).is_none(), "unknown id");
        assert!(
            r.activity(&entry(DM, 5), 0).is_none(),
            "a DM has its own chat_message"
        );
        r.view.marks.insert(ch(GENERAL), mid(5));
        assert!(
            r.activity(&entry(GENERAL, 5), 0).is_none(),
            "at the watermark"
        );
        assert!(r.activity(&entry(GENERAL, 4), 0).is_none(), "below it");
        let a = r.activity(&entry(GENERAL, 6), 0).unwrap();
        assert_eq!(title(&a), "Ana in #general");
        assert_eq!(a.popup.as_ref().unwrap().body, "");
        assert_eq!(a.popup.unwrap().target.message, Some(mid(6)));
    }

    #[test]
    fn an_activity_title_without_a_known_author_names_only_the_place() {
        let mut r = Rig::new();
        let mut e = entry(GENERAL, 6);
        e.author = None;
        assert_eq!(
            title(&r.activity(&e, 0).unwrap()),
            "New message in #general"
        );
        e.message = mid(7);
        e.mentions_you = true;
        assert_eq!(
            title(&r.activity(&e, 1).unwrap()),
            "You were mentioned in #general"
        );
    }

    #[test]
    fn a_rise_answered_by_an_entry_before_it_does_not_alert() {
        let mut r = Rig::new();
        let mut e = entry(GENERAL, 6);
        e.mentions_you = true;
        assert!(r.activity(&e, 0).is_some());
        r.rise(GENERAL, 0, 1, 1);
        assert_eq!(r.policy.next_due(), None);
        assert!(r.poll(10).is_empty());
    }

    #[test]
    fn a_rise_answered_by_an_entry_after_it_does_not_alert() {
        let mut r = Rig::new();
        r.rise(GENERAL, 0, 1, 0);
        assert_eq!(r.policy.next_due(), Some(r.at(3)));
        let mut e = entry(GENERAL, 6);
        e.mentions_you = true;
        assert!(r.activity(&e, 1).is_some());
        assert_eq!(r.policy.next_due(), None);
        assert!(r.poll(10).is_empty());
    }

    #[test]
    fn an_entry_credit_expires_and_answers_one_rise_only() {
        let mut r = Rig::new();
        let mut e = entry(GENERAL, 6);
        e.mentions_you = true;
        r.activity(&e, 0);
        r.rise(GENERAL, 0, 2, 1);
        assert_eq!(r.poll(4).len(), 1, "one of two rises was answered");
        let mut late = entry(GENERAL, 7);
        late.mentions_you = true;
        r.activity(&late, 10);
        r.rise(GENERAL, 2, 3, 14);
        assert_eq!(r.poll(17).len(), 1, "the credit had expired");
    }

    #[test]
    fn a_lowered_total_withdraws_pending_rises() {
        let mut r = Rig::new();
        r.rise(GENERAL, 0, 2, 0);
        r.rise(GENERAL, 2, 1, 1);
        assert!(r.policy.next_due().is_some());
        r.rise(GENERAL, 1, 0, 2);
        assert_eq!(r.policy.next_due(), None);
        assert!(r.poll(10).is_empty());
    }

    #[test]
    fn an_unanswered_rise_alerts_after_three_seconds() {
        let mut r = Rig::new();
        r.rise(GENERAL, 0, 1, 0);
        assert!(r.poll(2).is_empty());
        let alerts = r.poll(3);
        assert_eq!(alerts.len(), 1);
        let popup = alerts[0].popup.as_ref().unwrap();
        assert_eq!(popup.title, "You were mentioned in #general");
        assert_eq!(popup.body, "");
        assert_eq!(popup.target.message, None);
        assert_eq!(alerts[0].chime, Some(Chime::Mention));
        assert!(r.poll(10).is_empty());
    }

    #[test]
    fn a_rise_is_ignored_for_the_main_pane_dms_and_unknown_ids() {
        let mut r = Rig::new();
        r.rise(OTHER, 0, 1, 0);
        r.rise(DM, 0, 1, 0);
        r.rise(99, 0, 1, 0);
        assert_eq!(r.policy.next_due(), None);
    }

    #[test]
    fn suppress_everyone_keeps_rise_alerts_off() {
        let mut r = Rig::new();
        r.rise(GENERAL, 0, 1, 0);
        r.view.prefs.suppress_everyone = true;
        assert!(r.poll(3).is_empty());
    }

    #[test]
    fn a_thread_is_judged_and_named_by_its_parent() {
        let mut r = Rig::new();
        r.view.levels.insert(ch(PARENT), Level::Nothing);
        r.view.levels.insert(ch(THREAD), Level::All);
        let mut e = entry(THREAD, 6);
        e.mentions_you = true;
        assert!(r.activity(&e, 0).is_none(), "the parent's level rules");
        r.view.levels.insert(ch(PARENT), Level::All);
        let a = r.activity(&e, 1).unwrap();
        let popup = a.popup.unwrap();
        assert_eq!(popup.title, "Ana mentioned you in #dev \u{203a} plan");
        assert_eq!(popup.target.channel, ch(PARENT), "a click opens the parent");
        assert_eq!(popup.target.message, None);
        r.rise(THREAD, 0, 1, 10);
        let rise = r.poll(13);
        assert_eq!(
            rise[0].popup.as_ref().unwrap().title,
            "You were mentioned in #dev \u{203a} plan"
        );
    }

    #[test]
    fn a_thread_reply_opens_and_folds_as_its_parent() {
        let mut r = Rig::new();
        let a = r.msg(&message(THREAD, 5, ANA, "hi"), 0).unwrap();
        let popup = a.popup.unwrap();
        assert_eq!(popup.title, "Ana in #dev \u{203a} plan");
        assert_eq!(popup.target.channel, ch(PARENT), "a click opens the parent");
        assert_eq!(popup.target.message, None);
        assert!(
            r.msg(&message(PARENT, 6, ANA, "and here"), 1).is_none(),
            "one burst across the parent and its thread"
        );
    }

    #[test]
    fn an_open_thread_is_viewed_when_the_window_is_focused() {
        let mut r = Rig::new();
        r.view.focused = true;
        r.view.places.insert(ch(THREAD), thread(true));
        assert!(r.activity(&entry(THREAD, 6), 0).is_none());
        r.view.places.insert(ch(THREAD), thread(false));
        let a = r.activity(&entry(THREAD, 7), 1).unwrap();
        assert!(a.popup.is_none(), "focused elsewhere: chime only");
    }

    #[test]
    fn the_notice_names_the_server_and_honours_streamer_mode() {
        let mut r = Rig::new();
        r.view.label = Some("Home".into());
        let a = r.msg(&message(GENERAL, 5, ANA, "hi"), 0).unwrap();
        assert_eq!(title(&a), "Ana in #general \u{b7} Home");
        r.view.streamer = true;
        let a = r.msg(&message(GENERAL, 6, ANA, "private"), 10).unwrap();
        let popup = a.popup.unwrap();
        assert_eq!(
            (popup.title.as_str(), popup.body.as_str()),
            ("OwnCord", "New message")
        );
    }

    #[test]
    fn an_attachment_only_message_reads_as_an_attachment() {
        let mut r = Rig::new();
        let mut m = message(GENERAL, 5, ANA, "");
        m.attachments = serde_json::from_value(serde_json::json!([
            {"id": "a", "filename": "f.png", "size": 1},
            {"id": "b", "filename": "g.png", "size": 1}
        ]))
        .unwrap();
        let popup = r.msg(&m, 0).unwrap().popup.unwrap();
        assert_eq!(popup.body, "sent 2 attachments");
    }

    #[test]
    fn state_maps_stay_bounded() {
        let mut r = Rig::new();
        for n in 1..=(MAX_TRACKED as i64 * 2) {
            r.view
                .places
                .insert(ch(1000 + n), PlaceInfo::Channel { name: "c".into() });
            r.rise(1000 + n, 0, 1, 0);
            let mut e = entry(1000 + n, 5);
            e.mentions_you = true;
            r.activity(&e, 0);
            r.activity(&entry(1000 + n, 6), 0);
        }
        assert!(r.policy.pending.len() <= MAX_TRACKED);
        assert!(r.policy.credits.len() <= MAX_TRACKED);
        assert!(r.policy.last_alert.len() <= MAX_TRACKED);
    }
}
