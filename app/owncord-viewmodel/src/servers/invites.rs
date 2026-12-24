//! What the invites window shows of a server's invite links (UI-108): which
//! one stands on top, and which no longer work. The rules are J3vb/OwnCord's
//! (AGPL-3.0): `Client/src/features/invites/inviteManagerController.ts` and
//! `InviteManager.ts`.

use owncord_client::invites::Invite;

use crate::time::parse_rfc3339;

/// A link this many seconds from its end is not the one to hand out.
const FRESH_SECONDS: i64 = 24 * 3600;

/// Whether an invite can be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InviteState {
    /// For good.
    Lasting,
    /// For so many seconds more.
    Until(i64),
    /// As often used as it can be.
    UsedUp,
    /// Its time is over.
    Expired,
}

impl InviteState {
    /// The state of `invite` at `now` (Unix seconds). A time nobody can
    /// read counts as passed.
    #[must_use]
    pub fn of(invite: &Invite, now: i64) -> Self {
        if invite.max_uses.is_some_and(|most| invite.uses >= most) {
            return Self::UsedUp;
        }
        let Some(end) = &invite.expires_at else {
            return Self::Lasting;
        };
        match parse_rfc3339(&end.0) {
            Some(end) if end > now => Self::Until(end - now),
            _ => Self::Expired,
        }
    }

    /// Whether the link works.
    #[must_use]
    pub fn works(self) -> bool {
        matches!(self, Self::Lasting | Self::Until(_))
    }
}

/// The invite to hand out: the newest one `me` made that has no use limit
/// and works for longer than a day.
#[must_use]
pub fn invite_to_share(invites: &[Invite], me: &str, now: i64) -> Option<i64> {
    let good = |i: &&Invite| {
        let lasts = match InviteState::of(i, now) {
            InviteState::Lasting => true,
            InviteState::Until(left) => left > FRESH_SECONDS,
            _ => false,
        };
        lasts && i.max_uses.is_none() && !me.is_empty() && i.made_by == me
    };
    let made = |i: &&Invite| (i.made_at.as_ref()).and_then(|t| parse_rfc3339(&t.0));
    let best = (invites.iter().filter(good)).max_by_key(|i| (made(i), i.id));
    best.map(|i| i.id)
}

#[cfg(test)]
mod tests {
    use owncord_client::platform::deep_link::InviteCode;
    use owncord_client::types::Timestamp;

    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn at(seconds: i64) -> Option<Timestamp> {
        let t = jiff::Timestamp::from_second(NOW + seconds).unwrap();
        Some(Timestamp(t.to_string()))
    }

    fn invite(id: i64) -> Invite {
        Invite {
            id,
            code: InviteCode::new("3f9a").unwrap(),
            link: String::new(),
            made_by: "ann".into(),
            made_at: at(-id),
            uses: 0,
            max_uses: None,
            expires_at: None,
        }
    }

    #[test]
    fn a_link_works_until_its_end_or_its_last_use() {
        let mut i = invite(1);
        assert_eq!(InviteState::of(&i, NOW), InviteState::Lasting);
        i.expires_at = at(5);
        assert_eq!(InviteState::of(&i, NOW), InviteState::Until(5));
        assert_eq!(InviteState::of(&i, NOW + 5), InviteState::Expired);
        i.expires_at = Some(Timestamp("soon".into()));
        assert_eq!(InviteState::of(&i, NOW), InviteState::Expired);
        (i.uses, i.max_uses) = (2, Some(2));
        assert_eq!(InviteState::of(&i, NOW), InviteState::UsedUp);
    }

    /// The newest of the user's own that lasts; not somebody else's, a
    /// limited one or one that ends today.
    #[test]
    fn the_link_to_share_is_ones_own_and_lasts() {
        let (older, newest) = (invite(9), invite(5));
        let other = Invite {
            made_by: "bo".into(),
            ..invite(1)
        };
        let limited = Invite {
            max_uses: Some(5),
            ..invite(2)
        };
        let short = Invite {
            expires_at: at(FRESH_SECONDS),
            ..invite(3)
        };
        let all = [older, newest, other, limited, short];
        assert_eq!(invite_to_share(&all, "ann", NOW), Some(5));
        assert_eq!(invite_to_share(&all[2..], "ann", NOW), None);
        assert_eq!(invite_to_share(&all, "", NOW), None);
    }
}
