//! What message bodies refer to, answered from the live view models: member
//! and role names, channels by name, the signed-in user, and `<t:..>`
//! times in the reader's time zone.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

use gpui::{App, Hsla, SharedString};
use owncord_client::platform::deep_link::LinkHost;
use owncord_client::platform::server_key_for;
use owncord_client::types::{ChannelId, RoleId, UserId};
use owncord_ui::theme::parse_hex;
use owncord_ui::{Key, NoResolve, Resolve, Text, TimestampStyle};
use owncord_viewmodel::{RelUnit, TimeFormats, TimeZone, ViewModels, local_time, relative};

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
    /// The role colour of each member's name, as the member list picks it.
    name_colors: HashMap<UserId, Hsla>,
    /// Lower-case name to id.
    channels: HashMap<String, ChannelId>,
    channel_labels: HashMap<ChannelId, SharedString>,
    /// The keys of the servers signed in to.
    servers: HashSet<Arc<str>>,
}

impl NameIndex {
    /// A hash of every name and name colour a row can show and of who the
    /// reader is.
    /// Presence and voice updates leave it unchanged.
    pub(crate) fn fingerprint(m: &ViewModels, cx: &App) -> u64 {
        let mut h = DefaultHasher::new();
        me(m, cx).hash(&mut h);
        let members = m.members.read(cx);
        for member in members.members() {
            (member.user, &*member.name, &*member.row.username).hash(&mut h);
            (&member.row.role_ids, &*member.row.top_role).hash(&mut h);
        }
        for role in members.roles() {
            (role.id, &*role.name, role.color.as_deref(), role.position).hash(&mut h);
        }
        for c in m.tree.read(cx).groups().iter().flat_map(|g| &g.channels) {
            (c.id, &*c.name).hash(&mut h);
        }
        for key in signed_in(m, cx) {
            key.hash(&mut h);
        }
        h.finish()
    }

    /// The member name of `id`, `None` for someone not in the member list.
    pub(crate) fn member_name(&self, id: UserId) -> Option<SharedString> {
        self.users.get(&id).map(|(name, _)| name.clone())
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

    /// Indexes `m`.
    pub(crate) fn build(m: &ViewModels, cx: &App) -> Self {
        let me = me(m, cx);
        let members = m.members.read(cx);
        let mut index = Self {
            fingerprint: Self::fingerprint(m, cx),
            me,
            servers: signed_in(m, cx).cloned().collect(),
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
        for c in m.tree.read(cx).groups().iter().flat_map(|g| &g.channels) {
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
    m.tree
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
        timestamp_text(unix, style, self.tz, self.times, self.now)
    }

    fn invite(&self, host: Option<&LinkHost>) -> SharedString {
        let key = host.and_then(server_key_for);
        if key.is_some_and(|k| self.index.servers.contains(k.as_str())) {
            return Text::new(Key::InviteAlreadyIn).resolve();
        }
        NoResolve.invite(host)
    }
}

/// `<t:unix:style>` as text, written as the message headers are.
pub(crate) fn timestamp_text(
    unix: i64,
    style: TimestampStyle,
    tz: &TimeZone,
    times: &TimeFormats,
    now: i64,
) -> SharedString {
    if style == TimestampStyle::Relative {
        return relative_text(unix, now);
    }
    let Some(t) = local_time(unix, tz) else {
        return unix.to_string().into();
    };
    times.styled(t, style).into()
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
        };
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
