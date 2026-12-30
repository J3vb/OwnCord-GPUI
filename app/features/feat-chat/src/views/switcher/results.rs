//! What Ctrl+K can go to: the open server's channels, the user's DMs there,
//! people and the other servers.
//!
//! What the list holds and marks follows the current client's
//! `features/navigation/QuickSwitcher.ts` (J3vb/OwnCord, AGPL-3.0).

use std::collections::HashSet;

use gpui::{App, SharedString};
use owncord_client::types::{ChannelId, ChannelKind, SessionId, UserId};
use owncord_ui::kit::IconName;
use owncord_ui::{Key, Text, streamer};
use owncord_viewmodel::{DmEntry, ViewModels};

use crate::views::autocomplete::kind_label;

/// Where a result leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpTarget {
    /// A channel of the open server; a voice channel is joined.
    Channel(SessionId, ChannelId, ChannelKind),
    /// One of the user's DMs on the open server; `true` for a group.
    Dm(SessionId, ChannelId, bool),
    /// Someone on the open server the user has no DM with yet.
    Person(SessionId, UserId),
    /// A server with a live session.
    Server(SessionId),
}

impl JumpTarget {
    pub(super) fn glyph(self) -> IconName {
        match self {
            Self::Channel(_, _, kind) => kind_label(kind).0,
            Self::Dm(_, _, false) | Self::Person(..) => IconName::User,
            Self::Dm(_, _, true) => IconName::Users,
            Self::Server(_) => IconName::Server,
        }
    }
}

/// One result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpItem {
    /// The channel, DM, person or server name.
    pub label: SharedString,
    /// The channel's category, or nothing.
    pub detail: Option<SharedString>,
    /// Unread messages the user did not mute.
    pub unread: bool,
    /// Its unread mentions.
    pub mentions: u32,
    /// Where it leads.
    pub target: JumpTarget,
}

/// How well `name` matches the lowercase `query`: a prefix beats a word
/// start, which beats any other substring; `None` is no match.
fn rank(name: &str, query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let name = name.to_lowercase();
    let (before, _) = name.split_once(query)?;
    Some(if before.is_empty() {
        0
    } else if before.ends_with([' ', '-', '_']) {
        1
    } else {
        2
    })
}

/// The [`rank`] of a DM: by its title, or by any name of someone in it.
fn dm_rank(dm: &DmEntry, query: &str) -> Option<u8> {
    let peers = (dm.row.peers.iter()).flat_map(|p| [&p.display_name, &p.username]);
    let names = peers.chain([&dm.title]);
    names.filter_map(|name| rank(name, query)).min()
}

/// What a row is marked with: whether it has unread messages, and its unread
/// mentions. A muted conversation shows its mentions only, a voice channel
/// too, and the one that is being read no unread mark.
fn marks_of(
    m: &ViewModels,
    session: SessionId,
    id: ChannelId,
    voice: bool,
    cx: &App,
) -> (bool, u32) {
    let (unread, mentions) = m.activity.read(cx).unread(session, id);
    let here = m.navigator.read(cx).main_channel_shown() == Some(id);
    let quiet = here || voice || unread == 0 || m.muted(session, id, cx).is_some();
    (!quiet, mentions)
}

/// The results for `query`: the open server's channels and DMs, then
/// people the user has no DM with, then the servers, each part ranked by
/// [`rank`] and then in the order the sidebar and the Direct panel have.
/// Without a query it is all of them but the open server itself, and no
/// people: the Direct panel lists those. Places then go by where the user
/// was last, then what is unread, so Enter goes back.
pub fn jump_results(query: &str, m: &ViewModels, cx: &App) -> Vec<JumpItem> {
    let query = query.trim().to_lowercase();
    let tree = m.shown_tree().read(cx);
    let open = tree.session();
    let mut places: Vec<(u8, JumpItem)> = Vec::new();
    if let Some(session) = open {
        let marks = |id: ChannelId, voice: bool| marks_of(m, session, id, voice, cx);
        for group in tree.sidebar(m.sidebar_pins.read(cx)).iter() {
            for c in &group.channels {
                let Some(rank) = rank(&c.name, &query) else {
                    continue;
                };
                let voice = c.kind == ChannelKind::Voice;
                // Its own category, for a pinned channel too.
                let detail = match &c.category {
                    Some(name) => Some(SharedString::from(name.to_string())),
                    None => voice.then(|| Text::new(Key::VoiceCategory).resolve()),
                };
                let (unread, mentions) = marks(c.id, voice);
                let item = JumpItem {
                    label: SharedString::from(c.name.to_string()),
                    detail,
                    unread,
                    mentions,
                    target: JumpTarget::Channel(session, c.id, c.kind),
                };
                places.push((rank, item));
            }
        }
        for dm in m.direct.read(cx).entries(session) {
            let Some(rank) = dm_rank(dm, &query) else {
                continue;
            };
            let (unread, mentions) = marks(dm.id(), false);
            let item = JumpItem {
                label: SharedString::from(dm.title.to_string()),
                detail: None,
                unread,
                mentions,
                target: JumpTarget::Dm(session, dm.id(), dm.row.is_group),
            };
            places.push((rank, item));
        }
    }
    let mut people: Vec<(u8, JumpItem)> = Vec::new();
    if let Some(session) = open.filter(|_| !query.is_empty()) {
        let dms = m.direct.read(cx).entries(session);
        let singles = dms.iter().filter(|d| !d.row.is_group);
        let known: HashSet<UserId> = singles
            .flat_map(|d| d.row.peers.iter().map(|p| p.id))
            .collect();
        let me = m.servers.read(cx).user(session);
        let members = m.shown_members().read(cx);
        let shown = members.session() == Some(session);
        for p in members.members().iter().filter(|_| shown) {
            let fresh = Some(p.user) != me && !known.contains(&p.user);
            let Some(rank) = rank(&p.name, &query).filter(|_| fresh) else {
                continue;
            };
            let item = JumpItem {
                label: SharedString::from(p.name.to_string()),
                detail: None,
                unread: false,
                mentions: 0,
                target: JumpTarget::Person(session, p.user),
            };
            people.push((rank, item));
        }
    }
    let mut servers = Vec::new();
    for e in m.servers.read(cx).entries() {
        let session = (e.session).filter(|s| !query.is_empty() || open != Some(*s));
        let (Some(session), Some(rank)) = (session, rank(&e.name, &query)) else {
            continue;
        };
        let item = JumpItem {
            label: streamer::server_text(&e.key, &e.name, cx),
            detail: None,
            unread: e.unread,
            mentions: e.mentions,
            target: JumpTarget::Server(session),
        };
        servers.push((rank, item));
    }
    if let Some(session) = open.filter(|_| query.is_empty()) {
        let navigator = m.navigator.read(cx);
        let here = navigator.main_channel();
        let recent = navigator.recent(session).iter().copied();
        let recent: Vec<_> = recent.filter(|c| Some(*c) != here).collect();
        for (rank, item) in &mut places {
            let channel = match item.target {
                JumpTarget::Channel(_, c, _) | JumpTarget::Dm(_, c, _) => c,
                JumpTarget::Person(..) | JumpTarget::Server(_) => continue,
            };
            let unread = item.unread || item.mentions > 0;
            *rank = recent
                .iter()
                .position(|c| *c == channel)
                .map_or(if unread { 100 } else { 101 }, |at| {
                    u8::try_from(at).unwrap_or(99)
                });
        }
    }
    // Stable: the order above holds within a rank.
    places.sort_by_key(|(rank, _)| *rank);
    people.sort_by_key(|(rank, _)| *rank);
    servers.sort_by_key(|(rank, _)| *rank);
    let all = places.into_iter().chain(people).chain(servers);
    all.map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::rank;

    #[test]
    fn a_prefix_beats_a_word_start_beats_a_substring() {
        assert_eq!(rank("General", "gen"), Some(0));
        assert_eq!(rank("dev-general", "gen"), Some(1));
        assert_eq!(rank("regenerate", "gen"), Some(2));
        assert_eq!(rank("random", "gen"), None);
    }
}
