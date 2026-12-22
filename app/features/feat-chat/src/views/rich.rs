//! What message bodies refer to, answered from the live view models: member
//! and role names, channels by name, the signed-in user, and `<t:..>`
//! times in the reader's time zone.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, EntityId, Hsla, SharedString, Task};
use owncord_client::types::{ChannelId, Mentions, RoleId, UserId};
use owncord_ui::theme::parse_hex;
use owncord_ui::{Key, Resolve, Text, TimestampStyle};
use owncord_viewmodel::{RelUnit, TimeZone, ViewModels, local_time, relative};

/// What message bodies look up, indexed once per change of the names in
/// it, so drawing a row does no scans.
#[derive(Debug, Default)]
pub(crate) struct NameIndex {
    /// [`NameIndex::fingerprint`] of the models it was built from.
    pub(crate) fingerprint: u64,
    me: Option<UserId>,
    my_roles: HashSet<RoleId>,
    /// Display name and handle.
    users: HashMap<UserId, (SharedString, Arc<str>)>,
    roles: HashMap<RoleId, (SharedString, Option<Hsla>)>,
    /// Lower-case name to id.
    channels: HashMap<String, ChannelId>,
    channel_labels: HashMap<ChannelId, SharedString>,
}

impl NameIndex {
    /// A hash of every name a body can show and of who the reader is.
    /// Presence and voice updates leave it unchanged.
    pub(crate) fn fingerprint(m: &ViewModels, cx: &App) -> u64 {
        let mut h = DefaultHasher::new();
        me(m, cx).hash(&mut h);
        let members = m.members.read(cx);
        for member in members.members() {
            (member.user, &*member.name, &*member.row.username).hash(&mut h);
            member.row.role_ids.hash(&mut h);
        }
        for role in members.roles() {
            (role.id, &*role.name, role.color.as_deref()).hash(&mut h);
        }
        for c in m.tree.read(cx).groups().iter().flat_map(|g| &g.channels) {
            (c.id, &*c.name).hash(&mut h);
        }
        h.finish()
    }

    /// The member name of `id`, `None` for someone not in the member list.
    pub(crate) fn member_name(&self, id: UserId) -> Option<SharedString> {
        self.users.get(&id).map(|(name, _)| name.clone())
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

    /// Indexes `m`.
    pub(crate) fn build(m: &ViewModels, cx: &App) -> Self {
        let me = me(m, cx);
        let members = m.members.read(cx);
        let mut index = Self {
            fingerprint: Self::fingerprint(m, cx),
            me,
            ..Self::default()
        };
        for member in members.members() {
            if Some(member.user) == me {
                index.my_roles = member.row.role_ids.iter().copied().collect();
            }
            index.users.insert(
                member.user,
                (
                    member.name.to_string().into(),
                    Arc::clone(&member.row.username),
                ),
            );
        }
        for role in members.roles() {
            let color = role.color.as_deref().and_then(parse_hex);
            index
                .roles
                .insert(role.id, (role.name.to_string().into(), color));
        }
        for c in m.tree.read(cx).groups().iter().flat_map(|g| &g.channels) {
            index.channels.entry(c.name.to_lowercase()).or_insert(c.id);
            index
                .channel_labels
                .insert(c.id, format!("#{}", c.name).into());
        }
        index
    }
}

fn me(m: &ViewModels, cx: &App) -> Option<UserId> {
    m.tree
        .read(cx)
        .session()
        .and_then(|s| m.servers.read(cx).user(s))
}

/// A [`Resolve`] over the index, for one frame.
pub(crate) struct ChatResolve<'a> {
    pub(crate) index: &'a NameIndex,
    pub(crate) tz: &'a TimeZone,
    pub(crate) now: i64,
    /// How soon a relative time among the texts can read differently.
    pub(crate) soonest: Cell<Option<Duration>>,
}

impl<'a> ChatResolve<'a> {
    pub(crate) fn new(index: &'a NameIndex, tz: &'a TimeZone, now: i64) -> Self {
        Self {
            index,
            tz,
            now,
            soonest: Cell::new(None),
        }
    }
}

/// How long the relative text of `unix` may stay as it is: seconds count
/// by the second and minutes are at most a third of one behind. Hours and
/// longer follow with any other redraw.
fn relative_lasts(unix: i64, now: i64) -> Option<Duration> {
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
        timestamp_text(unix, style, self.tz, self.now)
    }
}

/// `<t:unix:style>` as text. Step 1 writes ISO dates and 24-hour times,
/// like the message headers (`owncord_viewmodel::time`); region formats
/// follow with the platform's region support.
pub(crate) fn timestamp_text(
    unix: i64,
    style: TimestampStyle,
    tz: &TimeZone,
    now: i64,
) -> SharedString {
    if style == TimestampStyle::Relative {
        return relative_text(unix, now);
    }
    let Some(t) = local_time(unix, tz) else {
        return unix.to_string().into();
    };
    let pattern = match style {
        TimestampStyle::ShortTime => "%H:%M",
        TimestampStyle::LongTime => "%H:%M:%S",
        TimestampStyle::ShortDate | TimestampStyle::LongDate => "%Y-%m-%d",
        TimestampStyle::ShortDateTime | TimestampStyle::Relative => "%Y-%m-%d %H:%M",
        TimestampStyle::LongDateTime => "%A %Y-%m-%d %H:%M",
    };
    t.strftime(pattern).to_string().into()
}

pub(crate) fn relative_text(unix: i64, now: i64) -> SharedString {
    let Some((future, n, unit)) = relative(unix, now) else {
        return Text::new(Key::RelNow).resolve();
    };
    let (one, many) = match unit {
        RelUnit::Second => (Key::RelSecond, Key::RelSeconds),
        RelUnit::Minute => (Key::RelMinute, Key::RelMinutes),
        RelUnit::Hour => (Key::RelHour, Key::RelHours),
        RelUnit::Day => (Key::RelDay, Key::RelDays),
        RelUnit::Month => (Key::RelMonth, Key::RelMonths),
        RelUnit::Year => (Key::RelYear, Key::RelYears),
    };
    let amount = if n == 1 {
        Text::new(one).resolve()
    } else {
        Text::new(many).arg("n", n.to_string()).resolve()
    };
    let key = if future { Key::RelIn } else { Key::RelAgo };
    Text::new(key).arg("amount", amount).resolve()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_follow_the_style_in_the_readers_zone() {
        let tz = TimeZone::UTC;
        let t = 1_700_000_000; // 2023-11-14 22:13:20 UTC
        let f = |s| timestamp_text(t, s, &tz, t + 7_200).to_string();
        assert_eq!(f(TimestampStyle::ShortTime), "22:13");
        assert_eq!(f(TimestampStyle::LongTime), "22:13:20");
        assert_eq!(f(TimestampStyle::ShortDate), "2023-11-14");
        assert_eq!(f(TimestampStyle::ShortDateTime), "2023-11-14 22:13");
        assert_eq!(f(TimestampStyle::LongDateTime), "Tuesday 2023-11-14 22:13");
        assert_eq!(f(TimestampStyle::Relative), "2 hours ago");
        assert_eq!(
            timestamp_text(t + 60, TimestampStyle::Relative, &tz, t),
            "in 1 minute"
        );
        assert_eq!(timestamp_text(t, TimestampStyle::Relative, &tz, t), "now");
        // Out of jiff's range: the number, never a panic.
        assert_eq!(
            timestamp_text(i64::MAX, TimestampStyle::ShortTime, &tz, t),
            i64::MAX.to_string()
        );
    }

    /// A near time counts on by itself: the view is drawn again when it
    /// reads differently, once, and not at all without such a time.
    #[gpui::test]
    fn a_relative_time_asks_for_a_redraw(cx: &mut gpui::TestAppContext) {
        let index = NameIndex::default();
        let asks = |unix, style| {
            let tz = TimeZone::UTC;
            let r = ChatResolve::new(&index, &tz, 1_000);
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
        let tz = TimeZone::UTC;
        let r = ChatResolve::new(&index, &tz, 0);
        assert_eq!(r.user_by_name("bob.", &[]), None);
        assert_eq!(
            r.user_by_name("BOB.", &[bob]),
            Some((bob, SharedString::from("@Bobby.")))
        );
    }

    #[test]
    fn a_name_mention_drops_trailing_dots_only_as_a_second_try() {
        assert_eq!(spellings("Bob."), [Some("bob.".into()), Some("bob".into())]);
        assert_eq!(spellings("bob"), [Some("bob".into()), None]);
        assert_eq!(spellings("..."), [Some("...".into()), None]);
    }
}
