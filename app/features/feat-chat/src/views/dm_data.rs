//! What the DM tabs, the "+N" menu and the Direct panel show and how the
//! dock lays them out: the sizes, how many tabs fit, a conversation's
//! line (title, last line, "typing...", counts, age).

use std::sync::Arc;

use gpui::{App, SharedString};
use owncord_client::types::{ChannelId, DmRow, SessionId, UserStatus, WindowKey};
use owncord_ui::{Key, RichText, Text, one_line, streamer};
use owncord_viewmodel::{
    CallMark, DmEntry, Member, TimeFormats, TimeZone, ViewModels, local_time, parse_rfc3339,
};

use super::rich::{ChatResolve, NameIndex};

/// One tab's width.
pub(super) const TAB_W: f32 = 200.;
/// The gap between two tabs, and before the Direct button.
pub(super) const GAP: f32 = 4.;
pub(super) const DIRECT_GAP: f32 = 6.;
/// How high the tabs and the "+N" button are.
pub(super) const TAB_H: f32 = 40.;
/// The "+N" button's width.
pub(super) const MORE_W: f32 = 56.;
/// The Direct button's width as an icon, where the user card leaves less
/// than it needs.
pub(super) const DIRECT_ICON_W: f32 = 38.;
pub(super) const PANEL_W: f32 = 330.;
pub(super) const MORE_MENU_W: f32 = 300.;

/// How many of `tabs` tabs fit in a dock `avail` px wide: all of them when
/// they and the Direct button fit, else as many as fit beside the "+N"
/// button. `direct` is the Direct button's width.
pub(super) fn tabs_fit(avail: f32, tabs: usize, direct: f32) -> usize {
    let room = avail - direct - DIRECT_GAP;
    let step = TAB_W + GAP;
    // The last one has no gap behind it.
    if tabs == 0 || tabs as f32 * step - GAP <= room {
        return tabs;
    }
    let fit = ((room - MORE_W) / step).floor().max(0.);
    (fit as usize).min(tabs)
}

/// The distance from the dock's right edge to the right edge of the
/// visible tab `k` of `fit`.
pub(super) fn tab_right(direct: f32, fit: usize, more: bool, k: usize) -> f32 {
    let behind = fit.saturating_sub(k + 1);
    direct + DIRECT_GAP + if more { MORE_W + GAP } else { 0. } + behind as f32 * (TAB_W + GAP)
}

/// How wide the Direct button is with a `name` that wide and the count
/// `number`: 10 px at its sides, a line around it, an icon of 16 px and 6 px
/// between its parts.
pub(super) fn direct_width(name: f32, number: u32) -> f32 {
    let badge = match number {
        0 => 0.,
        1..=9 => 22.,
        10..=99 => 29.,
        _ => 36.,
    };
    44. + name.ceil() + badge
}

/// The title of the DM `channel` of `session`, `None` when it is no open DM.
pub(super) fn dm_title(
    m: &ViewModels,
    session: SessionId,
    channel: ChannelId,
    cx: &App,
) -> Option<SharedString> {
    m.direct
        .read(cx)
        .entry(session, channel)
        .map(|e| SharedString::from(e.title.to_string()))
}

/// What the message box of a DM says while empty: that it waits for the
/// connection, "Message @name", or "Message name" for a group.
pub(super) fn dm_placeholder(
    models: &gpui::Entity<ViewModels>,
    session: SessionId,
    channel: ChannelId,
    cx: &App,
) -> Text {
    if super::offline::is_offline(models, cx) {
        return Text::new(Key::ComposerOffline);
    }
    let m = models.read(cx);
    let group = (m.direct.read(cx))
        .entry(session, channel)
        .is_some_and(|e| e.row.is_group);
    let key = if group {
        Key::ComposerPlaceholderGroup
    } else {
        Key::ComposerPlaceholderDm
    };
    Text::new(key).arg(
        "name",
        dm_title(m, session, channel, cx).unwrap_or_default(),
    )
}

/// When a conversation's newest message came, as its row writes it: the
/// time today, else the day ("Sep 29"), with the year for an older one.
pub(super) fn row_time(
    last_at: &str,
    now: i64,
    times: &TimeFormats,
    tz: &TimeZone,
) -> Option<SharedString> {
    let at = local_time(parse_rfc3339(last_at)?, tz)?;
    let today = local_time(now, tz)?.date();
    let date = at.date();
    let shown = if date == today {
        times.clock(at)
    } else if date.year() == today.year() {
        date.strftime("%b %-d").to_string()
    } else {
        date.strftime("%b %-d, %Y").to_string()
    };
    Some(shown.into())
}

/// When a message request was made, as its row writes it ("Sep 29, 2026,
/// 14:05").
pub(super) fn request_time(at: &str, times: &TimeFormats, tz: &TimeZone) -> Option<SharedString> {
    let at = local_time(parse_rfc3339(at)?, tz)?;
    let day = at.date().strftime("%b %-d, %Y");
    Some(format!("{day}, {}", times.clock(at)).into())
}

/// One conversation as the tabs, the menu and the panel show it.
#[derive(Debug, Clone)]
pub(super) struct ChatLine {
    pub(crate) id: ChannelId,
    pub(crate) title: SharedString,
    /// The name the avatar takes its letter and colour from.
    pub(crate) avatar_name: SharedString,
    pub(crate) status: UserStatus,
    /// The first two people of a group without an icon, for its picture.
    pub(crate) faces: Option<[(SharedString, Arc<str>); 2]>,
    /// The other person's picture, or the group's icon; empty for none.
    pub(crate) avatar: Arc<str>,
    pub(crate) session: SessionId,
    /// How many people a group has, the viewer included; `None` for a 1:1.
    pub(crate) members: Option<usize>,
    /// What a 1:1's other person plays or listens to.
    pub(crate) activity: Option<SharedString>,
    /// It is on screen: the popup's or the main pane's conversation.
    pub(crate) active: bool,
    /// It has a tab.
    pub(crate) tab: bool,
    /// The last line as plain words (empty for only a file), or "No
    /// messages yet".
    pub(crate) preview: SharedString,
    pub(crate) typing: bool,
    /// Its call.
    pub(crate) call: Option<CallMark>,
    /// Its mentions when it has any (each is one of the unread messages too),
    /// else its unread messages.
    pub(crate) count: u32,
    pub(crate) mentions: u32,
    pub(crate) muted: bool,
    pub(crate) time: Option<SharedString>,
}

/// What the pill of a count stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pill {
    /// A mention is in it.
    Mention,
    /// Messages.
    Unread,
    /// Messages of a muted conversation.
    Muted,
}

impl ChatLine {
    /// Its name is dimmed: it is muted, nobody mentioned the user in it and
    /// it is not on screen (as a muted channel's row).
    pub(super) fn quiet(&self) -> bool {
        self.muted && self.mentions == 0 && !self.active
    }

    pub(super) fn pill(&self) -> Pill {
        match (self.mentions, self.muted) {
            (1.., _) => Pill::Mention,
            (0, false) => Pill::Unread,
            (0, true) => Pill::Muted,
        }
    }
}

/// A stranger's held message as one plain line: it names nobody and hides
/// its spoilers.
pub(super) fn held_line(
    m: &ViewModels,
    held: &owncord_client::types::RequestPreview,
    now: i64,
    cx: &App,
) -> SharedString {
    plain_line(m, &held.content, &NameIndex::default(), now, cx)
}

/// `rich` as one plain line, with the names in `names`.
fn plain_line(
    m: &ViewModels,
    rich: &RichText,
    names: &NameIndex,
    now: i64,
    cx: &App,
) -> SharedString {
    let resolve = ChatResolve {
        index: names,
        tz: m.tz(),
        times: m.times.read(cx),
        now,
        emoji: None,
        streaming: owncord_ui::streamer::on(cx),
        soonest: std::cell::Cell::default(),
    };
    one_line(rich, &resolve)
}

/// What `member` does now: the game, else the song.
pub(super) fn activity_line(member: &Member) -> Option<SharedString> {
    let p = &member.presence;
    let (key, arg, what) = match (&p.activity, &p.listening) {
        (Some(game), _) => (Key::MemberPlaying, "game", &game.name),
        (None, Some(song)) => (Key::MemberListening, "song", &song.title),
        (None, None) => return None,
    };
    Some(Text::new(key).arg(arg, what.to_string()).resolve())
}

/// A person's name in a DM: the nickname, else the handle.
fn peer_name(p: &owncord_client::types::DmPeer) -> SharedString {
    SharedString::from(if p.display_name.is_empty() {
        p.username.to_string()
    } else {
        p.display_name.to_string()
    })
}

/// The member list's row of the DM's first person: fresher than the DM row's
/// copy.
fn peer_member<'a>(
    m: &ViewModels,
    session: SessionId,
    entry: &DmEntry,
    cx: &'a App,
) -> Option<&'a Member> {
    let members = m.shown_members().read(cx);
    let first = entry.row.peers.first()?;
    (members.session() == Some(session)).then(|| members.member(first.id))?
}

/// The presence of the DM's first person.
pub(super) fn peer_status(
    m: &ViewModels,
    session: SessionId,
    entry: &DmEntry,
    cx: &App,
) -> UserStatus {
    let first = || entry.row.peers.first().map(|p| p.status);
    peer_member(m, session, entry, cx)
        .map(|x| x.presence.status)
        .or_else(first)
        .unwrap_or(UserStatus::Offline)
}

/// Whether a DM's newest message is a blocked person's. The server's list
/// names no author, so when neither a live message nor the loaded ones do,
/// it is one when everybody else in the DM is blocked.
fn blocked_preview(m: &ViewModels, session: SessionId, row: &DmRow, cx: &App) -> bool {
    let blocks = m.blocks.read(cx);
    if blocks.users(session).is_empty() || row.preview.text().is_empty() {
        return false;
    }
    let loaded = m.open_window(WindowKey(row.id)).map(|w| w.read(cx));
    let author = row.last_author.or_else(|| {
        let w = loaded.filter(|w| w.session() == Some(session))?;
        Some(w.row_by_id(row.last_message?)?.row.author)
    });
    match author {
        Some(author) => blocks.is_blocked(session, author),
        None => !row.peers.is_empty() && row.peers.iter().all(|p| blocks.is_blocked(session, p.id)),
    }
}

/// The newest message of a DM as one line.
pub(super) fn last_message(
    m: &ViewModels,
    session: SessionId,
    entry: &DmEntry,
    names: &NameIndex,
    now: i64,
    cx: &App,
) -> SharedString {
    if entry.row.last_at.is_empty() && entry.row.preview.text().is_empty() {
        Text::new(Key::DmNoMessages).resolve()
    } else if blocked_preview(m, session, &entry.row, cx) {
        Text::new(Key::BlockedMessage).resolve()
    } else {
        plain_line(m, &entry.row.preview, names, now, cx)
    }
}

/// `entry` as a line.
pub(super) fn chat_line(
    m: &ViewModels,
    session: SessionId,
    entry: &DmEntry,
    names: &NameIndex,
    now: i64,
    cx: &App,
) -> ChatLine {
    let first = entry.row.peers.first();
    let member = peer_member(m, session, entry, cx);
    let status = peer_status(m, session, entry, cx);
    let avatar_name = first.map_or_else(|| SharedString::from(entry.title.to_string()), peer_name);
    let group = entry.row.is_group;
    let nav = m.navigator.read(cx);
    let (unread, mentions) = m.activity.read(cx).unread(session, entry.id());
    let preview = last_message(m, session, entry, names, now, cx);
    let icon = Some(&entry.row.icon).filter(|i| group && !i.is_empty());
    let avatar = match (icon, member) {
        (Some(icon), _) => Arc::clone(icon),
        (None, _) if group => Arc::default(),
        (None, Some(member)) => member.row.avatar.clone().unwrap_or_default(),
        (None, None) => first.map(|p| Arc::clone(&p.avatar)).unwrap_or_default(),
    };
    let face = |p: &owncord_client::types::DmPeer| (peer_name(p), Arc::clone(&p.avatar));
    ChatLine {
        id: entry.id(),
        session,
        title: SharedString::from(entry.title.to_string()),
        faces: (group && icon.is_none())
            .then(|| match &*entry.row.peers {
                [a, b, ..] => Some([face(a), face(b)]),
                _ => None,
            })
            .flatten(),
        members: group.then(|| entry.row.peers.len() + 1),
        activity: (member.filter(|_| !group))
            .and_then(activity_line)
            .map(|line| streamer::line(&line, cx).0),
        active: nav.open_dm() == Some(entry.id()) || nav.main_channel() == Some(entry.id()),
        tab: nav.dm_tabs().contains(&entry.id()),
        avatar_name,
        avatar,
        status,
        preview,
        typing: !m.activity.read(cx).typing(session, entry.id()).is_empty(),
        call: m.dm_call(session, entry.id(), cx).mark(),
        count: if mentions > 0 { mentions } else { unread },
        mentions,
        muted: m.muted(session, entry.id(), cx).is_some(),
        time: row_time(&entry.row.last_at, now, m.times.read(cx), m.tz()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_that_fit_all_show_and_the_rest_go_behind_the_button() {
        let step = TAB_W + GAP;
        // Room for the Direct button and four tabs.
        let wide = 90. + DIRECT_GAP + 4. * step - GAP;
        assert_eq!(tabs_fit(wide, 4, 90.), 4);
        assert_eq!(tabs_fit(wide - 1., 4, 90.), 3);
        assert_eq!(tabs_fit(wide, 0, 90.), 0);
        // Five tabs: the "+N" button takes room, so three tabs fit.
        assert_eq!(tabs_fit(wide, 5, 90.), 3);
        // Unmeasured (first frame): everything shows.
        assert_eq!(tabs_fit(f32::INFINITY, 20, 90.), 20);
        // No room at all: every tab is behind the button.
        assert_eq!(tabs_fit(10., 3, 90.), 0);
    }

    #[test]
    fn a_popup_lines_up_with_the_right_edge_of_its_tab() {
        let step = TAB_W + GAP;
        // The last visible tab sits next to the Direct button...
        let last = 90. + DIRECT_GAP;
        assert!((tab_right(90., 3, false, 2) - last).abs() < 0.01);
        // ...the one before it a tab further, and the "+N" button pushes
        // them all left.
        assert!((tab_right(90., 3, false, 1) - (last + step)).abs() < 0.01);
        assert!((tab_right(90., 3, true, 2) - (last + MORE_W + GAP)).abs() < 0.01);
    }

    #[test]
    fn a_row_says_the_time_today_and_else_the_day() {
        // 2026-12-19T10:00:00Z, seen in UTC.
        let now = 1_797_674_400;
        let (times, tz) = (TimeFormats::default(), TimeZone::UTC);
        let at = |secs: i64| {
            let t = jiff_free_rfc3339(now - secs);
            row_time(&t, now, &times, &tz).map(|s| s.to_string())
        };
        let clock = local_time(now - 3_600, &tz).map(|t| times.clock(t));
        assert_eq!(at(3_600), clock);
        assert_eq!(at(2 * 86_400).as_deref(), Some("Dec 17"));
        let old = row_time("2025-03-02T10:00:00Z", now, &times, &tz);
        assert_eq!(old.map(|s| s.to_string()).as_deref(), Some("Mar 2, 2025"));
        assert_eq!(row_time("", now, &times, &tz), None);
    }

    /// `unix` as an RFC 3339 UTC time, without a date library (the sample
    /// time is 2026-12-19T10:00:00Z).
    fn jiff_free_rfc3339(unix: i64) -> String {
        let base = 1_797_674_400_i64; // 2026-12-19T10:00:00Z
        let diff = unix - base;
        let secs_of_day = (10 * 3_600 + diff).rem_euclid(86_400);
        let day = 19 + (10 * 3_600 + diff).div_euclid(86_400);
        let (month, day) = if day >= 1 { (12, day) } else { (11, 30 + day) };
        format!(
            "2026-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
            secs_of_day / 3_600,
            secs_of_day % 3_600 / 60,
            secs_of_day % 60
        )
    }
}
