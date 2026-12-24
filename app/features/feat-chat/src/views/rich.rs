//! What message bodies refer to, answered from the live view models: member
//! and role names, channels by name, the signed-in user, and `<t:..>`
//! times in the reader's time zone.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, EntityId, Hsla, SharedString, Task};
use owncord_client::platform::deep_link::LinkHost;
use owncord_client::platform::server_key_for;
use owncord_client::types::{Byline, ChannelId, Mentions, MessageRow, RoleId, SessionId, UserId};
use owncord_services::{Spot, avatar_picture, file_picture};
use owncord_ui::AvatarPicture;
use owncord_ui::theme::parse_hex;
use owncord_ui::{EmojiPicture, Key, NoResolve, Resolve, Text, TimestampStyle, timestamp_text};
use owncord_viewmodel::{Revision, TimeFormats, TimeZone, ViewModels};

/// What message bodies look up, indexed once per change of the names in
/// it, so drawing a row does no scans.
#[derive(Debug, Default)]
pub(crate) struct NameIndex {
    /// The names it was built from.
    pub(crate) seen: SeenNames,
    me: Option<UserId>,
    my_roles: HashSet<RoleId>,
    /// Display name and handle.
    users: HashMap<UserId, (SharedString, Arc<str>)>,
    /// The members' pictures.
    avatars: HashMap<UserId, Arc<str>>,
    roles: HashMap<RoleId, (SharedString, Option<Hsla>)>,
    /// The role colour of each member's name, as the member list picks it.
    name_colors: HashMap<UserId, Hsla>,
    /// Lower-case name to id.
    channels: HashMap<String, ChannelId>,
    channel_labels: HashMap<ChannelId, SharedString>,
    session: Option<SessionId>,
    /// The server's own emoji, by shortcode.
    emoji: HashMap<Arc<str>, i64>,
    shortcodes: Vec<Arc<str>>,
    /// The keys of the servers signed in to.
    servers: HashSet<Arc<str>>,
}

/// The names an index was built with, or some rows measured.
#[derive(Debug, Default, Clone)]
pub(crate) struct SeenNames {
    /// What moves when a name does, and with less than that too.
    revs: Cell<Option<Revs>>,
    hash: Cell<u64>,
}

/// The viewer, the revisions of the members and of the channels (with the
/// emoji), and a hash of the servers signed in to.
type Revs = (Option<UserId>, Revision, Revision, u64);

impl SeenNames {
    /// The names as they are.
    pub(crate) fn now(m: &ViewModels, cx: &App) -> Self {
        let seen = Self::default();
        seen.moved(m, cx);
        seen
    }

    /// The same for the same names.
    pub(crate) fn hash(&self) -> u64 {
        self.hash.get()
    }

    /// Whether a name changed since the last time this was asked. Who is
    /// present and who speaks come several times a second and move no
    /// revision, so only what is left has every name looked at.
    pub(crate) fn moved(&self, m: &ViewModels, cx: &App) -> bool {
        let mut servers = DefaultHasher::new();
        signed_in(m, cx).for_each(|key| key.hash(&mut servers));
        let revs = Some((
            me(m, cx),
            m.shown_members().read(cx).rows_rev(),
            m.shown_tree().read(cx).rows_rev(),
            servers.finish(),
        ));
        if self.revs.replace(revs) == revs {
            debug_assert_eq!(self.hash.get(), NameIndex::fingerprint(m, cx));
            return false;
        }
        let hash = NameIndex::fingerprint(m, cx);
        self.hash.replace(hash) != hash
    }
}

impl NameIndex {
    /// A hash of every name, picture and name colour a row can show and of who the
    /// reader is.
    /// Presence and voice updates leave it unchanged.
    fn fingerprint(m: &ViewModels, cx: &App) -> u64 {
        let mut h = DefaultHasher::new();
        me(m, cx).hash(&mut h);
        let members = m.shown_members().read(cx);
        for member in members.members() {
            (member.user, &*member.name, &*member.row.username).hash(&mut h);
            (&member.row.role_ids, &*member.row.top_role).hash(&mut h);
            member.row.avatar.hash(&mut h);
        }
        for role in members.roles() {
            (role.id, &*role.name, role.color.as_deref(), role.position).hash(&mut h);
        }
        for c in m
            .shown_tree()
            .read(cx)
            .groups()
            .iter()
            .flat_map(|g| &g.channels)
        {
            (c.id, &*c.name).hash(&mut h);
        }
        let session = m.shown_tree().read(cx).session();
        session.hash(&mut h);
        for e in session.map(|s| m.emoji(s)).unwrap_or_default() {
            (e.id, &*e.shortcode).hash(&mut h);
        }
        for key in signed_in(m, cx) {
            key.hash(&mut h);
        }
        h.finish()
    }

    /// The sign-in the names are of.
    pub(crate) fn session(&self) -> Option<SessionId> {
        self.session
    }

    /// The member name of `id`, `None` for someone not in the member list.
    pub(crate) fn member_name(&self, id: UserId) -> Option<SharedString> {
        self.users.get(&id).map(|(name, _)| name.clone())
    }

    /// The picture of the member `id`.
    pub(crate) fn picture(&self, id: UserId, spot: Spot) -> Option<AvatarPicture> {
        avatar_picture(self.session?, self.avatars.get(&id)?, spot)
    }

    /// The picture of `row`'s author: a member's own, a webhook's, or for
    /// who is no member any more the one the message came with.
    pub(crate) fn author_picture(&self, row: &MessageRow, spot: Spot) -> Option<AvatarPicture> {
        let author = (row.byline == Byline::Member).then_some(row.author);
        self.byline_picture(author, &row.byline, row.author_avatar.as_deref(), spot)
    }

    /// [`Self::author_picture`] of a quoted message.
    pub(crate) fn byline_picture(
        &self,
        author: Option<UserId>,
        byline: &Byline,
        avatar: Option<&str>,
        spot: Spot,
    ) -> Option<AvatarPicture> {
        match byline {
            Byline::Webhook { avatar_id } => file_picture(self.session?, avatar_id.as_ref()?, spot),
            Byline::Imported { .. } => None,
            Byline::Member => match author.filter(|a| self.users.contains_key(a)) {
                Some(member) => self.picture(member, spot),
                None => avatar_picture(self.session?, avatar?, spot),
            },
        }
    }

    /// The username of `id`, `None` for someone not in the member list.
    pub(crate) fn username(&self, id: UserId) -> Option<SharedString> {
        self.users
            .get(&id)
            .map(|(_, handle)| handle.to_string().into())
    }

    /// Whether the server says `m` mentions the viewer: them, a role they
    /// hold, or everyone.
    pub(crate) fn mentions_viewer(&self, m: &Mentions) -> bool {
        m.everyone
            || m.here
            || self.me.is_some_and(|me| m.users.contains(&me))
            || m.roles.iter().any(|r| self.my_roles.contains(r))
    }

    /// The name an id token (`<@7>`, `<@&3>`) shows.
    pub(crate) fn token_name(&self, token: &str) -> Option<String> {
        let id = token.strip_prefix("<@")?.strip_suffix('>')?;
        let name = match id.strip_prefix('&') {
            Some(role) => &self.roles.get(&RoleId::new(role.parse().ok()?)?)?.0,
            None => &self.users.get(&UserId::new(id.parse().ok()?)?)?.0,
        };
        Some(name.to_string())
    }

    /// The picture of the server emoji `shortcode` (without colons), decoded
    /// for `side` physical pixels; `None` when the server has no such emoji
    /// or its picture did not load.
    pub(crate) fn emoji_picture(
        &self,
        shortcode: &str,
        side: u32,
        cx: &App,
    ) -> Option<EmojiPicture> {
        let id = *self.emoji.get(shortcode.to_lowercase().as_str())?;
        owncord_services::emoji_picture(self.session?, id, side, cx)
    }

    /// The shortcodes of the server's own emoji, in the server's order.
    pub(crate) fn server_emoji(&self) -> &[Arc<str>] {
        &self.shortcodes
    }

    /// Whether `emoji` (as sent) can be used here: a Unicode emoji, or a
    /// `:shortcode:` this server has.
    pub(crate) fn has_emoji(&self, emoji: &str) -> bool {
        shortcode(emoji).is_none_or(|code| self.emoji.contains_key(code))
    }

    /// The picture of `emoji` as sent, when it is a `:shortcode:` of this
    /// server, decoded for `points` at `scale`.
    pub(crate) fn picture_of(
        &self,
        emoji: &str,
        points: f32,
        scale: f32,
        cx: &App,
    ) -> Option<EmojiPicture> {
        self.emoji_picture(shortcode(emoji)?, physical(points, scale), cx)
    }

    /// The role colour of `id`'s name, as the server set it.
    pub(crate) fn name_color(&self, id: UserId) -> Option<Hsla> {
        self.name_colors.get(&id).copied()
    }

    /// The viewer.
    pub(crate) fn viewer(&self) -> Option<UserId> {
        self.me
    }

    /// An index of `members` (id, member name) seen by `me`.
    #[cfg(test)]
    pub(crate) fn for_tests(me: Option<UserId>, members: &[(i64, &str)]) -> Self {
        let mut index = Self {
            me,
            ..Self::default()
        };
        for (id, name) in members {
            if let Some(id) = UserId::new(*id) {
                index
                    .users
                    .insert(id, ((*name).to_owned().into(), Arc::from(*name)));
            }
        }
        index
    }

    /// Puts an index of the names as they are in `names`, unless they are
    /// those it has. Returns whether it did.
    pub(crate) fn renew(names: &RefCell<Rc<Self>>, m: &ViewModels, cx: &App) -> bool {
        let index = Rc::clone(&names.borrow());
        let moved = index.seen.moved(m, cx);
        if moved {
            names.replace(Rc::new(Self::build(index.seen.clone(), m, cx)));
        }
        moved
    }

    fn build(seen: SeenNames, m: &ViewModels, cx: &App) -> Self {
        let me = me(m, cx);
        let members = m.shown_members().read(cx);
        let session = m.shown_tree().read(cx).session();
        let emoji = session.map(|s| m.emoji(s)).unwrap_or_default();
        let mut index = Self {
            seen,
            me,
            session,
            emoji: (emoji.iter())
                .map(|e| (Arc::clone(&e.shortcode), e.id))
                .collect(),
            shortcodes: emoji.iter().map(|e| Arc::clone(&e.shortcode)).collect(),
            servers: signed_in(m, cx).cloned().collect(),
            ..Self::default()
        };
        for member in members.members() {
            if Some(member.user) == me {
                index.my_roles = member.row.role_ids.iter().copied().collect();
            }
            if let Some(avatar) = &member.row.avatar {
                index.avatars.insert(member.user, Arc::clone(avatar));
            }
            index.users.insert(
                member.user,
                (
                    member.name.to_string().into(),
                    Arc::clone(&member.row.username),
                ),
            );
        }
        for entry in members.groups().iter().flat_map(|g| &g.entries) {
            let member = members.members().get(entry.index);
            let color = entry.color.as_deref().and_then(parse_hex);
            if let (Some(member), Some(color)) = (member, color) {
                index.name_colors.insert(member.user, color);
            }
        }
        for role in members.roles() {
            let color = role.color.as_deref().and_then(parse_hex);
            index
                .roles
                .insert(role.id, (role.name.to_string().into(), color));
        }
        for c in m
            .shown_tree()
            .read(cx)
            .groups()
            .iter()
            .flat_map(|g| &g.channels)
        {
            index.channels.entry(c.name.to_lowercase()).or_insert(c.id);
            index
                .channel_labels
                .insert(c.id, format!("#{}", c.name).into());
        }
        index
    }
}

/// The keys of the servers with a live session.
fn signed_in<'a>(m: &ViewModels, cx: &'a App) -> impl Iterator<Item = &'a Arc<str>> + use<'a> {
    let servers = m.servers.read(cx).entries().iter();
    servers.filter(|e| e.session.is_some()).map(|e| &e.key)
}

fn me(m: &ViewModels, cx: &App) -> Option<UserId> {
    m.shown_tree()
        .read(cx)
        .session()
        .and_then(|s| m.servers.read(cx).user(s))
}

/// A [`Resolve`] over the index, for one frame.
pub(crate) struct ChatResolve<'a> {
    pub(crate) index: &'a NameIndex,
    pub(crate) tz: &'a TimeZone,
    pub(crate) times: &'a TimeFormats,
    pub(crate) now: i64,
    /// How soon a relative time among the texts can read differently.
    pub(crate) soonest: Cell<Option<Duration>>,
    /// Where server emoji pictures come from and the side they are decoded
    /// for, in physical pixels; without it shortcodes show as text.
    pub(crate) emoji: Option<(&'a App, u32)>,
}

/// How long the relative text of `unix` may stay as it is: seconds count
/// by the second and minutes are at most a third of one behind. Hours and
/// longer follow with any other redraw.
pub(crate) fn relative_lasts(unix: i64, now: i64) -> Option<Duration> {
    match unix.abs_diff(now) {
        0..60 => Some(Duration::from_secs(1)),
        60..3_600 => Some(Duration::from_secs(20)),
        3_600..86_400 => Some(Duration::from_secs(600)),
        _ => None,
    }
}

/// Draws the rows again when a relative time in them ("in 5 minutes")
/// moves on. It waits only while such a time is on screen.
#[derive(Default)]
pub(crate) struct RelativeClock(RefCell<Option<(Instant, Task<()>)>>);

impl RelativeClock {
    /// Redraws `view` in `wait`, or sooner when that was asked already.
    pub(crate) fn redraw_in(&self, wait: Duration, view: EntityId, cx: &App) {
        let now = cx.background_executor().now();
        let due = now + wait;
        let mut next = self.0.borrow_mut();
        if next.as_ref().is_some_and(|(at, _)| *at > now && *at <= due) {
            return;
        }
        let timer = cx.background_executor().timer(wait);
        let task = cx.spawn(async move |cx| {
            timer.await;
            cx.update(|cx| cx.notify(view));
        });
        *next = Some((due, task));
    }
}

/// The code of `emoji` when it is a `:shortcode:`.
fn shortcode(emoji: &str) -> Option<&str> {
    emoji.strip_prefix(':')?.strip_suffix(':')
}

/// `points` as physical pixels at `scale`.
pub(crate) fn physical(points: f32, scale: f32) -> u32 {
    (points * scale).ceil().clamp(1.0, 1024.0) as u32
}

/// The username spellings `@token` may mean, as the current client tries
/// them (J3vb/OwnCord `Client/src/features/messaging/mentions.ts`,
/// `mentionSpellings`): as typed, then without trailing `.` and `-`.
fn spellings(token: &str) -> [Option<String>; 2] {
    let lower = token.to_lowercase();
    let trimmed = lower.trim_end_matches(['.', '-']);
    let second = (!trimmed.is_empty() && trimmed != lower).then(|| trimmed.to_owned());
    [Some(lower), second]
}

impl Resolve for ChatResolve<'_> {
    fn user(&self, id: UserId) -> Option<SharedString> {
        self.index.users.get(&id).map(|(name, _)| name.clone())
    }

    fn user_by_name(&self, name: &str, among: &[UserId]) -> Option<(UserId, SharedString)> {
        spellings(name).into_iter().flatten().find_map(|s| {
            among.iter().find_map(|&id| {
                let (shown, handle) = self.index.users.get(&id)?;
                (handle.to_lowercase() == s).then(|| {
                    // What the token matched through past the handle stays.
                    let tail = name.get(handle.len()..).unwrap_or_default();
                    (id, format!("@{shown}{tail}").into())
                })
            })
        })
    }

    fn username(&self, id: UserId) -> Option<SharedString> {
        self.index.username(id)
    }

    fn is_me(&self, id: UserId) -> bool {
        self.index.me == Some(id)
    }

    fn role(&self, id: RoleId) -> Option<(SharedString, Option<Hsla>)> {
        self.index.roles.get(&id).cloned()
    }

    fn holds_role(&self, id: RoleId) -> bool {
        self.index.my_roles.contains(&id)
    }

    fn channel_by_name(&self, name: &str) -> Option<ChannelId> {
        self.index.channels.get(&name.to_lowercase()).copied()
    }

    fn channel_label(&self, id: ChannelId) -> Option<SharedString> {
        self.index.channel_labels.get(&id).cloned()
    }

    fn timestamp(&self, unix: i64, style: TimestampStyle) -> SharedString {
        if style == TimestampStyle::Relative
            && let Some(lasts) = relative_lasts(unix, self.now)
        {
            let soonest = self.soonest.get().map_or(lasts, |s| s.min(lasts));
            self.soonest.set(Some(soonest));
        }
        timestamp_text(unix, style, self.tz, self.times, self.now)
    }

    fn invite(&self, host: Option<&LinkHost>) -> SharedString {
        let key = host.and_then(server_key_for);
        if key.is_some_and(|k| self.index.servers.contains(k.as_str())) {
            return Text::new(Key::InviteAlreadyIn).resolve();
        }
        // While streaming the chip does not say which server it is.
        let streaming = (self.emoji).is_some_and(|(cx, _)| owncord_ui::streamer::on(cx));
        NoResolve.invite(host.filter(|_| !streaming))
    }

    fn custom_emoji(&self, shortcode: &str) -> Option<EmojiPicture> {
        let (cx, side) = self.emoji?;
        self.index.emoji_picture(shortcode, side, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_follow_the_style_in_the_readers_zone() {
        let tz = TimeZone::UTC;
        let times = TimeFormats::default();
        let t = 1_700_000_000; // 2023-11-14 22:13:20 UTC
        let f = |s| timestamp_text(t, s, &tz, &times, t + 7_200).to_string();
        assert_eq!(f(TimestampStyle::ShortTime), "22:13");
        assert_eq!(f(TimestampStyle::LongTime), "22:13:20");
        assert_eq!(f(TimestampStyle::ShortDate), "2023-11-14");
        assert_eq!(
            f(TimestampStyle::ShortDateTime),
            "November 14, 2023 at 22:13"
        );
        assert_eq!(
            f(TimestampStyle::LongDateTime),
            "Tuesday, November 14, 2023 at 22:13"
        );
        assert_eq!(f(TimestampStyle::Relative), "2 hours ago");
        assert_eq!(
            timestamp_text(t + 60, TimestampStyle::Relative, &tz, &times, t),
            "in 1 minute"
        );
        assert_eq!(
            timestamp_text(t, TimestampStyle::Relative, &tz, &times, t),
            "now"
        );
        // Out of jiff's range: the number, never a panic.
        assert_eq!(
            timestamp_text(i64::MAX, TimestampStyle::ShortTime, &tz, &times, t),
            i64::MAX.to_string()
        );
    }

    /// Who is present and who speaks have no name looked at again; a new
    /// name, a role, a channel and another server do.
    #[gpui::test]
    fn names_are_seen_again_only_when_one_may_have_changed(cx: &mut gpui::TestAppContext) {
        use owncord_client::types::{
            DeltaGroup, DeltaKind, MemberRow, PresenceRow, Rev, RoleRow, UserStatus,
        };
        use owncord_viewmodel::fixtures;
        let [here, other] = [1, 2].map(|n| SessionId::new(n).unwrap());
        let models = cx.update(|cx| {
            let m =
                gpui::AppContext::new(cx, |cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            fixtures::load(&m, here, 3, cx);
            m
        });
        let names = RefCell::default();
        assert!(cx.update(|cx| NameIndex::renew(&names, models.read(cx), cx)));
        let revs = |cx: &mut gpui::TestAppContext| {
            let moved = cx.update(|cx| NameIndex::renew(&names, models.read(cx), cx));
            (moved, names.borrow().seen.revs.get())
        };
        let apply = |cx: &mut gpui::TestAppContext, kind| {
            let group = DeltaGroup::new(here, Rev(9), vec![kind]);
            cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
        };
        let before = revs(cx);
        assert!(!before.0);

        let fox = UserId::new(2).unwrap();
        let presence = Arc::new(PresenceRow::new(UserStatus::Dnd));
        apply(
            cx,
            DeltaKind::PresenceChanged {
                user: fox,
                presence,
            },
        );
        cx.update(|cx| fixtures::call(&models, here, Duration::ZERO, cx));
        assert_eq!(revs(cx), before, "nothing to look at");

        let row = MemberRow::new(fox, "fox").with_display_name(Some("Cooper"));
        apply(cx, DeltaKind::MemberChanged { row: Arc::new(row) });
        assert!(revs(cx).0, "a name");
        let role = RoleRow::new(RoleId::new(1).unwrap(), "Harbour master", 9);
        let roles = Arc::from([Arc::new(role)]);
        apply(cx, DeltaKind::RolesChanged { roles });
        assert!(revs(cx).0, "a role");
        let mut channels = fixtures::channels().to_vec();
        channels.pop();
        let channels = channels.into();
        apply(cx, DeltaKind::ChannelTreeChanged { channels });
        assert!(revs(cx).0, "a channel");
        cx.update(|cx| fixtures::load(&models, other, 3, cx));
        assert!(revs(cx).0, "another server");
    }

    /// A near time counts on by itself: the view is drawn again when it
    /// reads differently, once, and not at all without such a time.
    #[gpui::test]
    fn a_relative_time_asks_for_a_redraw(cx: &mut gpui::TestAppContext) {
        let index = NameIndex::default();
        let asks = |unix, style| {
            let (tz, times) = (TimeZone::UTC, TimeFormats::default());
            let r = ChatResolve {
                index: &index,
                tz: &tz,
                times: &times,
                now: 1_000,
                soonest: Cell::default(),
                emoji: None,
            };
            r.timestamp(unix, style);
            r.soonest.get()
        };
        let secs = |s| Some(Duration::from_secs(s));
        assert_eq!(asks(1_030, TimestampStyle::Relative), secs(1));
        assert_eq!(asks(1_300, TimestampStyle::Relative), secs(20));
        assert_eq!(asks(1_000_000, TimestampStyle::Relative), None);
        assert_eq!(asks(1_030, TimestampStyle::ShortTime), None);

        let view = cx.update(|cx| gpui::AppContext::new(cx, |_| ()));
        let drawn = std::rc::Rc::new(Cell::new(0));
        let count = std::rc::Rc::clone(&drawn);
        cx.update(|cx| cx.observe(&view, move |_, _| count.set(count.get() + 1)))
            .detach();
        let clock = RelativeClock::default();
        cx.update(|cx| {
            clock.redraw_in(Duration::from_secs(20), view.entity_id(), cx);
            clock.redraw_in(Duration::from_secs(1), view.entity_id(), cx);
            clock.redraw_in(Duration::from_secs(20), view.entity_id(), cx);
        });
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(drawn.get(), 1);
        cx.executor().advance_clock(Duration::from_secs(30));
        cx.run_until_parked();
        assert_eq!(drawn.get(), 1);
    }

    /// `@bob.` resolves to bob only when the server listed bob, and shows
    /// bob's display name with the dot kept.
    #[test]
    fn a_name_mention_shows_the_display_name_of_a_listed_user() {
        let bob = UserId::new(4).unwrap();
        let mut index = NameIndex::default();
        index.users.insert(bob, ("Bobby".into(), Arc::from("bob")));
        let r = ChatResolve {
            index: &index,
            tz: &TimeZone::UTC,
            times: &TimeFormats::default(),
            now: 0,
            emoji: None,
            soonest: Cell::default(),
        };
        assert_eq!(r.user_by_name("bob.", &[]), None);
        assert_eq!(
            r.user_by_name("BOB.", &[bob]),
            Some((bob, SharedString::from("@Bobby.")))
        );
    }

    /// While streaming a pasted invite does not name its server.
    #[gpui::test]
    fn an_invite_names_its_server_unless_streaming(cx: &mut gpui::TestAppContext) {
        let index = NameIndex::default();
        let host = LinkHost::new("chat.example").unwrap();
        let reads = |cx: &App| {
            ChatResolve {
                index: &index,
                tz: &TimeZone::UTC,
                times: &TimeFormats::default(),
                now: 0,
                emoji: Some((cx, 1)),
                soonest: Cell::default(),
            }
            .invite(Some(&host))
        };
        assert_eq!(cx.update(|cx| reads(cx)), "Join chat.example");
        cx.update(|cx| owncord_ui::streamer::set(true, cx));
        assert_eq!(cx.update(|cx| reads(cx)), "Join with an invite link");
    }

    #[test]
    fn a_name_mention_drops_trailing_dots_only_as_a_second_try() {
        assert_eq!(spellings("Bob."), [Some("bob.".into()), Some("bob".into())]);
        assert_eq!(spellings("bob"), [Some("bob".into()), None]);
        assert_eq!(spellings("..."), [Some("...".into()), None]);
    }
}
