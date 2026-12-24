//! Members, their presence and activity, roles, timeouts and the status timer.

use super::*;
use owncord_proto::payloads::UserStatus;
use owncord_proto::{RoleId, UserId};
use owncord_text::is_blank;
use std::fmt;
use std::sync::Arc;

/// A server member's profile and roles (protocol.md "ready" `members[]`,
/// `member_join`, `member_update`, `user_update`). Presence is a separate
/// row ([`PresenceRow`]) so a status flip does not touch the profile.
/// Content-bearing (`about`): `Debug` prints ids and sizes.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemberRow {
    /// User id.
    pub id: UserId,
    /// The name to render: the display name when set and not blank,
    /// otherwise the username. Derived: change it only through
    /// [`MemberRow::with_username`] and [`MemberRow::with_display_name`].
    pub name: Arc<str>,
    /// The unique handle; mentions resolve against it.
    pub username: Arc<str>,
    /// Nickname, `None` when unset.
    pub display_name: Option<Arc<str>>,
    /// Avatar file path, `None` when unset.
    pub avatar: Option<Arc<str>>,
    /// Every role held, top role first; the tail in server order (sort it
    /// by role position when needed, protocol.md "member_update").
    pub role_ids: Arc<[RoleId]>,
    /// Lower-case name of the top role, as the server sends it.
    pub top_role: Arc<str>,
    /// About Me text, `None` when unset.
    pub about: Option<Arc<str>>,
    /// Profile banner file path, `None` when unset.
    pub banner: Option<Arc<str>>,
    /// Banner colour (`#rgb` or `#rrggbb`), `None` when unset.
    pub banner_color: Option<Arc<str>>,
    /// Account creation time (RFC 3339), `None` from an older server.
    pub created_at: Option<Arc<str>>,
    /// Long-term voice E2EE identity key (base64), `None` when unpublished.
    pub identity_public_key: Option<Arc<str>>,
}

impl MemberRow {
    /// A member with only a handle: no nickname, roles or profile.
    pub fn new(id: UserId, username: &str) -> Self {
        let username = clean_name(username);
        Self {
            id,
            name: Arc::clone(&username),
            username,
            display_name: None,
            avatar: None,
            role_ids: Arc::from([]),
            top_role: Arc::from(""),
            about: None,
            banner: None,
            banner_color: None,
            created_at: None,
            identity_public_key: None,
        }
    }

    /// Sets the nickname and recomputes [`MemberRow::name`].
    #[must_use]
    pub fn with_display_name(mut self, display_name: Option<&str>) -> Self {
        self.display_name = display_name.map(clean_name);
        self.rename();
        self
    }

    /// Sets the handle and recomputes [`MemberRow::name`].
    #[must_use]
    pub fn with_username(mut self, username: &str) -> Self {
        self.username = clean_name(username);
        self.rename();
        self
    }

    fn rename(&mut self) {
        self.name = match self.display_name.as_ref().filter(|n| !is_blank(n)) {
            Some(n) => Arc::clone(n),
            None => Arc::clone(&self.username),
        };
    }
}

impl fmt::Debug for MemberRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemberRow")
            .field("id", &self.id)
            .field("name_len", &self.name.len())
            .field("roles", &self.role_ids.len())
            .field("about_len", &self.about.as_ref().map_or(0, |a| a.len()))
            .finish_non_exhaustive()
    }
}

/// The game a member is playing (`activity`). Content-bearing: `Debug`
/// prints sizes.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GameActivity {
    /// Game name, never blank.
    pub name: Arc<str>,
    /// When it started, Unix ms.
    pub started_at_ms: i64,
}

/// The song a member is listening to (`listening`). Content-bearing:
/// `Debug` prints sizes.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListeningActivity {
    /// Title, never blank.
    pub title: Arc<str>,
    /// Artist, may be empty.
    pub artist: Arc<str>,
    /// Player app, never blank.
    pub player: Arc<str>,
    /// When the song would have started, Unix ms.
    pub started_at_ms: i64,
    /// Length in ms; 0 when unknown.
    pub duration_ms: u64,
}

impl GameActivity {
    /// A game; `None` for a blank name (no game).
    pub fn new(name: &str, started_at_ms: i64) -> Option<Self> {
        let name = clean_name(name);
        (!is_blank(&name)).then_some(Self {
            name,
            started_at_ms,
        })
    }
}

impl fmt::Debug for GameActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GameActivity")
            .field("name_len", &self.name.len())
            .field("started_at_ms", &self.started_at_ms)
            .finish()
    }
}

impl ListeningActivity {
    /// A song; `None` when the title or player is blank (no song).
    pub fn new(
        title: &str,
        artist: &str,
        player: &str,
        started_at_ms: i64,
        duration_ms: u64,
    ) -> Option<Self> {
        let (title, player) = (clean_name(title), clean_name(player));
        (!is_blank(&title) && !is_blank(&player)).then(|| Self {
            title,
            artist: clean_name(artist),
            player,
            started_at_ms,
            duration_ms,
        })
    }
}

impl fmt::Debug for ListeningActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListeningActivity")
            .field("title_len", &self.title.len())
            .field("started_at_ms", &self.started_at_ms)
            .field("duration_ms", &self.duration_ms)
            .finish_non_exhaustive()
    }
}

/// A member's presence as this viewer sees it (protocol.md "presence").
/// Content-bearing (`custom_status`): `Debug` prints sizes.
#[derive(Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct PresenceRow {
    /// Status; per viewer.
    pub status: UserStatus,
    /// Custom status line, `None` when unset.
    pub custom_status: Option<Arc<str>>,
    /// Shown as on the phone app.
    pub mobile: bool,
    /// Game, `None` when none.
    pub activity: Option<GameActivity>,
    /// Song, `None` when none.
    pub listening: Option<ListeningActivity>,
    /// The viewer's own row only: when their status goes back to Online,
    /// Unix ms.
    pub until_ms: Option<i64>,
    /// The viewer's own row only: when the custom status clears, Unix ms.
    pub custom_until_ms: Option<i64>,
}

impl PresenceRow {
    /// A presence with only a status.
    pub fn new(status: UserStatus) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }
}

impl fmt::Debug for PresenceRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PresenceRow")
            .field("status", &self.status)
            .field(
                "custom_status_len",
                &self.custom_status.as_ref().map_or(0, |s| s.len()),
            )
            .field("mobile", &self.mobile)
            .field("activity", &self.activity.is_some())
            .field("listening", &self.listening.is_some())
            .finish()
    }
}

/// A server role (protocol.md "ready" `roles[]`, `roles_update`).
/// `Debug` prints the name's size only.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RoleRow {
    /// Role id.
    pub id: RoleId,
    /// Name.
    pub name: Arc<str>,
    /// Colour (`#rrggbb`), `None` when unset.
    pub color: Option<Arc<str>>,
    /// Permission bits.
    pub permissions: u64,
    /// Sort position; higher ranks first.
    pub position: i64,
    /// The default role every member holds.
    pub is_default: bool,
    /// Its own member-list group. A role from an older server that omits
    /// the flag is hoisted (the reducer reads absent as `true`).
    pub hoist: bool,
    /// Any member may mention it.
    pub mentionable: bool,
}

impl RoleRow {
    /// A role with a name and position and every flag off.
    pub fn new(id: RoleId, name: &str, position: i64) -> Self {
        Self {
            id,
            name: clean_name(name),
            color: None,
            permissions: 0,
            position,
            is_default: false,
            hoist: false,
            mentionable: false,
        }
    }
}

impl fmt::Debug for RoleRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoleRow")
            .field("id", &self.id)
            .field("name_len", &self.name.len())
            .field("position", &self.position)
            .finish_non_exhaustive()
    }
}

/// One active member timeout this viewer may see (`member_timeouts`). The
/// reducer parses the time once and drops entries it cannot read; a
/// consumer treats an entry as ended once now passes `expires_at_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemberTimeout {
    /// The member.
    pub user: UserId,
    /// When it ends, Unix ms on this device's clock.
    pub expires_at_ms: i64,
}

impl MemberTimeout {
    /// A timeout of `user` ending at `expires_at_ms`.
    pub const fn new(user: UserId, expires_at_ms: i64) -> Self {
        Self {
            user,
            expires_at_ms,
        }
    }

    /// Whether it is still in force at `now_ms`.
    pub const fn active_at(&self, now_ms: i64) -> bool {
        now_ms < self.expires_at_ms
    }
}

/// A status that ends by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusTimer {
    /// The status: Idle, Do Not Disturb or Invisible.
    pub status: UserStatus,
    /// When Online comes back, Unix ms.
    pub until_ms: i64,
}

impl StatusTimer {
    /// The timer of `status` until `until_ms`; `None` for a status that
    /// cannot end.
    #[must_use]
    pub fn new(status: UserStatus, until_ms: i64) -> Option<Self> {
        let ends = matches!(
            status,
            UserStatus::Idle | UserStatus::Dnd | UserStatus::Invisible
        );
        ends.then_some(Self { status, until_ms })
    }
}
