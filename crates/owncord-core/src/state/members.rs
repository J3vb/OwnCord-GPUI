//! Members, roles and timeouts: the `members` reducer of section 5.5
//! (protocol.md "Initial State (ready)", "Member Updates", "user_update",
//! "member_timeouts").
//!
//! Profile and presence are kept apart ([`MemberRow`], [`PresenceRow`]),
//! so a status flip never replaces a profile row. Unchanged rows keep
//! their `Arc` across a `ready`.

use super::*;
use crate::delta::DeltaKind;
use crate::rows::{
    GameActivity, ListeningActivity, MemberRow, MemberTimeout, PresenceRow, RoleRow, clean_name,
};
use owncord_proto::UserId;
use owncord_proto::payloads::{
    MemberJoin, MemberUpdate, Presence, ReadyActivity, ReadyListening, UserStatus, UserUpdate,
    WireActivity, WireListening, WireMember, WireRole, WireTimeout,
};
use owncord_text::is_blank;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The member-side domain state of one session.
#[derive(Debug, Default)]
pub struct Members {
    rows: BTreeMap<UserId, Arc<MemberRow>>,
    presence: BTreeMap<UserId, Arc<PresenceRow>>,
    clock_offset_ms: i64,
    roles: Arc<[Arc<RoleRow>]>,
    timeouts: Arc<[MemberTimeout]>,
}

/// What `ready` carries for the member side.
#[derive(Debug, Clone, Copy)]
pub struct ReadyMembers<'a> {
    /// `members[]`.
    pub members: &'a [WireMember],
    /// `roles[]`.
    pub roles: &'a [WireRole],
    /// `member_timeouts[]`; `None` from an older server.
    pub timeouts: Option<&'a [WireTimeout]>,
    /// `activities[]`; `None` without the capability.
    pub activities: Option<&'a [ReadyActivity]>,
    /// `listening[]`; `None` without the capability.
    pub listening: Option<&'a [ReadyListening]>,
}

fn arc_opt(s: Option<&String>) -> Option<Arc<str>> {
    s.map(|v| Arc::from(v.as_str()))
}

/// Most roles held of a server, and for one member: what they allow together
/// is worked out for each drawing. A server takes 64.
const MAX_ROLES: usize = 250;

/// A custom status as it may be drawn; `None` when nothing would show.
fn status_line(s: Option<&String>) -> Option<Arc<str>> {
    s.map(|v| clean_name(v)).filter(|v| !is_blank(v))
}

/// A top role's name in lower case. `ready` sends it so, `member_update` as
/// it was typed.
fn role_name(s: &str) -> Arc<str> {
    clean_name(&s.to_lowercase())
}

fn row_from_wire(m: &WireMember) -> MemberRow {
    let mut row = MemberRow::new(m.id, &m.username).with_display_name(m.display_name.as_deref());
    row.avatar = arc_opt(m.avatar.as_ref());
    row.role_ids = distinct(&m.role_ids, MAX_ROLES);
    row.top_role = role_name(m.role.as_deref().unwrap_or(""));
    row.about = arc_opt(m.about.as_ref());
    row.banner = arc_opt(m.banner.as_ref());
    row.banner_color = arc_opt(m.banner_color.as_ref());
    row.created_at = arc_opt(m.created_at.as_ref());
    row.identity_public_key = arc_opt(m.identity_public_key.as_ref());
    row
}

fn role_from_wire(r: &WireRole) -> RoleRow {
    let mut row = RoleRow::new(r.id, &r.name, r.position);
    row.color = arc_opt(r.color.as_ref());
    row.permissions = r.permissions;
    row.is_default = r.is_default;
    row.hoist = r.hoist.unwrap_or(true);
    row.mentionable = r.mentionable;
    row
}

/// Parses timeouts onto this device's clock (`clock_offset_ms`: the server's
/// minus ours), dropping entries whose time cannot be read. Sorted by user
/// id.
fn timeouts_from_wire(list: &[WireTimeout], clock_offset_ms: i64) -> Arc<[MemberTimeout]> {
    let mut out: Vec<MemberTimeout> = list
        .iter()
        .filter_map(|t| match t.expires_at.parse::<jiff::Timestamp>() {
            Ok(at) => {
                let at = at.as_millisecond().saturating_sub(clock_offset_ms);
                Some(MemberTimeout::new(t.user_id, at))
            }
            Err(_) => {
                tracing::warn!(
                    user = t.user_id.get(),
                    "timeout with an unreadable end time dropped"
                );
                None
            }
        })
        .collect();
    out.sort_by_key(|t| t.user);
    out.dedup_by_key(|t| t.user);
    out.into()
}

fn game(w: &WireActivity) -> Option<GameActivity> {
    GameActivity::new(&w.name, w.started_at)
}

fn song(w: &WireListening) -> Option<ListeningActivity> {
    ListeningActivity::new(
        &w.title,
        w.artist.as_deref().unwrap_or(""),
        &w.player,
        w.started_at,
        w.duration_ms,
    )
}

/// `old` with what a presence frame says.
fn merged(old: &PresenceRow, p: &Presence) -> PresenceRow {
    // An offline member shows no text, game or song (protocol.md), even
    // when an older server leaves those keys out.
    if p.status == UserStatus::Offline {
        return PresenceRow::new(UserStatus::Offline);
    }
    let mut next = old.clone();
    next.status = p.status;
    next.mobile = p.mobile;
    if let Some(c) = &p.custom_status {
        next.custom_status = status_line(c.as_ref());
    }
    if let Some(a) = &p.activity {
        next.activity = a.as_ref().and_then(game);
    }
    if let Some(l) = &p.listening {
        next.listening = l.as_ref().and_then(song);
    }
    next
}

/// Whether two maps hold the same `Arc`s under the same keys.
fn same_arcs<T>(a: &BTreeMap<UserId, Arc<T>>, b: &BTreeMap<UserId, Arc<T>>) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|((ka, va), (kb, vb))| ka == kb && Arc::ptr_eq(va, vb))
}

/// Keeps `old` when it equals `new`, so unchanged rows keep their `Arc`.
fn keep<T: PartialEq>(old: Option<&Arc<T>>, new: T) -> Arc<T> {
    match old {
        Some(o) if **o == new => Arc::clone(o),
        _ => Arc::new(new),
    }
}

impl Members {
    /// Empty state.
    pub fn new() -> Self {
        Self::default()
    }

    /// The server's clock minus this device's, for times read from now on.
    pub fn set_clock_offset(&mut self, ms: i64) {
        self.clock_offset_ms = ms;
    }

    /// The member, if known.
    pub fn get(&self, user: UserId) -> Option<&Arc<MemberRow>> {
        self.rows.get(&user)
    }

    /// The member's presence, if known.
    pub fn presence(&self, user: UserId) -> Option<&Arc<PresenceRow>> {
        self.presence.get(&user)
    }

    /// Every member count.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// No member known.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The role list.
    pub fn roles(&self) -> &Arc<[Arc<RoleRow>]> {
        &self.roles
    }

    /// The timeout list.
    pub fn timeouts(&self) -> &Arc<[MemberTimeout]> {
        &self.timeouts
    }

    /// `ready`: replaces members, presence, roles and timeouts. Emits a
    /// `MembersSnapshot` when any member or presence changed, and the role
    /// and timeout lists when they changed.
    pub fn apply_ready(&mut self, r: ReadyMembers<'_>) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        let games: BTreeMap<UserId, GameActivity> = r
            .activities
            .unwrap_or_default()
            .iter()
            .filter_map(|a| game(&a.activity).map(|g| (a.user_id, g)))
            .collect();
        let songs: BTreeMap<UserId, ListeningActivity> = r
            .listening
            .unwrap_or_default()
            .iter()
            .filter_map(|l| song(&l.listening).map(|s| (l.user_id, s)))
            .collect();
        let mut rows = BTreeMap::new();
        let mut presence = BTreeMap::new();
        for m in r.members {
            let row = keep(self.rows.get(&m.id), row_from_wire(m));
            let mut p = PresenceRow::new(m.status.unwrap_or_default());
            if p.status != UserStatus::Offline {
                p.custom_status = status_line(m.custom_status.as_ref());
                p.mobile = m.mobile;
            }
            p.activity = games.get(&m.id).cloned();
            p.listening = songs.get(&m.id).cloned();
            presence.insert(m.id, keep(self.presence.get(&m.id), p));
            rows.insert(m.id, row);
        }
        let changed = !same_arcs(&rows, &self.rows) || !same_arcs(&presence, &self.presence);
        self.rows = rows;
        self.presence = presence;
        if changed {
            out.push(self.snapshot());
        }
        out.extend(self.set_roles(r.roles));
        if let Some(t) = r.timeouts {
            out.extend(self.set_timeouts(t));
        } else if !self.timeouts.is_empty() {
            self.timeouts = Arc::from([]);
            out.push(DeltaKind::TimeoutsChanged {
                timeouts: Arc::clone(&self.timeouts),
            });
        }
        out
    }

    /// The whole member list as a snapshot delta.
    pub fn snapshot(&self) -> DeltaKind {
        let offline = Arc::new(PresenceRow::default());
        DeltaKind::MembersSnapshot {
            members: self
                .rows
                .iter()
                .map(|(id, row)| {
                    let p = self.presence.get(id).unwrap_or(&offline);
                    (Arc::clone(row), Arc::clone(p))
                })
                .collect::<Vec<_>>()
                .into(),
        }
    }

    /// `member_join`: adds or replaces the member; their presence takes the
    /// frame's status (absent reads as offline). A present member keeps the
    /// custom status, game and song a presence told before (a presence
    /// follows the join); an offline one shows none.
    pub fn apply_join(&mut self, j: &MemberJoin) -> Vec<DeltaKind> {
        let id = j.user.id;
        let mut out = Vec::new();
        let row = keep(self.rows.get(&id), row_from_wire(&j.user));
        if !self.rows.get(&id).is_some_and(|o| Arc::ptr_eq(o, &row)) {
            self.rows.insert(id, Arc::clone(&row));
            out.push(DeltaKind::MemberChanged { row });
        }
        let status = j.status.unwrap_or_default();
        // Offline shows no text, game or song, as in `ready`; otherwise
        // what a presence told before stays until the next presence.
        let mut p = match self.presence.get(&id) {
            Some(p) if status != UserStatus::Offline => (**p).clone(),
            _ => PresenceRow::default(),
        };
        p.status = status;
        out.extend(self.set_presence(id, p));
        out
    }

    /// `member_update` and each entry of `member_update_batch`, in order.
    /// Members this client does not know are skipped.
    pub fn apply_role_updates(&mut self, updates: &[MemberUpdate]) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        for u in updates {
            let Some(old) = self.rows.get(&u.user_id) else {
                continue;
            };
            let mut row = (**old).clone();
            row.role_ids = distinct(&u.role_ids, MAX_ROLES);
            row.top_role = role_name(&u.role);
            if row == **old {
                continue;
            }
            let row = Arc::new(row);
            self.rows.insert(u.user_id, Arc::clone(&row));
            out.push(DeltaKind::MemberChanged { row });
        }
        out
    }

    /// `user_update`: replaces the profile; an absent nullable field keeps
    /// the held value, `null` clears it. Unknown users are ignored.
    pub fn apply_user_update(&mut self, u: &UserUpdate) -> Vec<DeltaKind> {
        let Some(old) = self.rows.get(&u.user_id) else {
            return Vec::new();
        };
        let patch = |held: &Option<Arc<str>>, sent: &Option<Option<String>>| match sent {
            None => held.clone(),
            Some(v) => arc_opt(v.as_ref()),
        };
        let display = patch(&old.display_name, &u.display_name);
        let mut row = (**old)
            .clone()
            .with_username(&u.username)
            .with_display_name(display.as_deref());
        row.avatar = patch(&old.avatar, &u.avatar);
        row.about = patch(&old.about, &u.about);
        row.banner = patch(&old.banner, &u.banner);
        row.banner_color = patch(&old.banner_color, &u.banner_color);
        // A full snapshot: no key means none is published (a peer that
        // pinned one sees the change).
        row.identity_public_key = arc_opt(u.identity_public_key.as_ref());
        if row == **old {
            return Vec::new();
        }
        let row = Arc::new(row);
        self.rows.insert(u.user_id, Arc::clone(&row));
        vec![DeltaKind::MemberChanged { row }]
    }

    /// `member_ban`: the member and their presence leave.
    pub fn apply_ban(&mut self, user: UserId) -> Vec<DeltaKind> {
        let had = self.rows.remove(&user).is_some();
        let had_presence = self.presence.remove(&user).is_some();
        if had || had_presence {
            vec![DeltaKind::MemberRemoved { user }]
        } else {
            Vec::new()
        }
    }

    /// `roles_update` (and `ready.roles`): the whole list, as sent, up to
    /// [`MAX_ROLES`].
    pub fn set_roles(&mut self, roles: &[WireRole]) -> Vec<DeltaKind> {
        let next: Vec<Arc<RoleRow>> = (roles.iter().take(MAX_ROLES))
            .map(|r| {
                let old = self.roles.iter().find(|o| o.id == r.id);
                keep(old, role_from_wire(r))
            })
            .collect();
        if next.len() == self.roles.len()
            && next
                .iter()
                .zip(self.roles.iter())
                .all(|(a, b)| Arc::ptr_eq(a, b))
        {
            return Vec::new();
        }
        self.roles = next.into();
        vec![DeltaKind::RolesChanged {
            roles: Arc::clone(&self.roles),
        }]
    }

    /// `member_timeouts` (and `ready.member_timeouts`): the whole list.
    pub fn set_timeouts(&mut self, list: &[WireTimeout]) -> Vec<DeltaKind> {
        let next = timeouts_from_wire(list, self.clock_offset_ms);
        if *next == *self.timeouts {
            return Vec::new();
        }
        self.timeouts = next;
        vec![DeltaKind::TimeoutsChanged {
            timeouts: Arc::clone(&self.timeouts),
        }]
    }

    /// Sets a known member's presence. Unknown users are ignored (a member
    /// the list lacks arrives first as `member_join`).
    pub fn set_presence(&mut self, user: UserId, p: PresenceRow) -> Vec<DeltaKind> {
        if !self.rows.contains_key(&user) {
            return Vec::new();
        }
        if self.presence.get(&user).is_some_and(|o| **o == p) {
            return Vec::new();
        }
        let presence = Arc::new(p);
        self.presence.insert(user, Arc::clone(&presence));
        vec![DeltaKind::PresenceChanged { user, presence }]
    }

    /// `presence`, or one `presence_batch` entry: the frame's status and
    /// every field it carries; an absent field keeps the held value. A
    /// member shown offline is never shown on the phone.
    pub fn apply_presence(&mut self, p: &Presence) -> Vec<DeltaKind> {
        let Some(old) = self.presence.get(&p.user_id) else {
            return self.set_presence(p.user_id, merged(&PresenceRow::default(), p));
        };
        let next = merged(old, p);
        self.set_presence(p.user_id, next)
    }

    /// `presence_batch`: the entries in order. With `full`, every known
    /// member the frame leaves out is offline, with no custom status, game
    /// or song (what `ready` shows for an offline member).
    pub fn apply_presence_batch(&mut self, updates: &[Presence], full: bool) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        if full {
            let listed: std::collections::BTreeSet<UserId> =
                updates.iter().map(|u| u.user_id).collect();
            let gone: Vec<UserId> = self.ids().filter(|id| !listed.contains(id)).collect();
            for id in gone {
                out.extend(self.set_presence(id, PresenceRow::new(UserStatus::Offline)));
            }
        }
        for u in updates {
            out.extend(self.apply_presence(u));
        }
        out
    }

    /// Every known member id.
    pub fn ids(&self) -> impl Iterator<Item = UserId> + '_ {
        self.rows.keys().copied()
    }
}

impl DomainState {
    /// `member_ban`, `user_update` and the like go through
    /// [`DomainState::members_mut`]; a `user_update` of the signed-in user
    /// also renames their echoes.
    pub fn apply_user_update(&mut self, u: &owncord_proto::payloads::UserUpdate) -> Vec<DeltaKind> {
        let mut out = self.members.apply_user_update(u);
        if self.dms.user_update(u) {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        if let Some(me) = self.me.as_mut()
            && me.id == u.user_id
        {
            // From the frame itself: the member list may not hold the
            // signed-in user (an empty or older `ready`).
            me.name = match &u.display_name {
                Some(Some(n)) if !is_blank(&clean_name(n)) => clean_name(n),
                Some(_) => clean_name(&u.username),
                None => self
                    .members
                    .get(u.user_id)
                    .map_or_else(|| Arc::clone(&me.name), |r| Arc::clone(&r.name)),
            };
        }
        out
    }

    /// `member_ban`: the member leaves and stops typing.
    pub fn apply_ban(&mut self, user: UserId) -> Vec<DeltaKind> {
        let mut out = self.typing.user_gone(user);
        out.extend(self.members.apply_ban(user));
        out
    }
}

#[cfg(test)]
mod tests;
