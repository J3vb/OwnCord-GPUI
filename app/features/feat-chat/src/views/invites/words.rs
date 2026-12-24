//! What the window says about a link and its terms.

use owncord_client::invites::Invite;
use owncord_ui::{Key, Text, UserText};
use owncord_viewmodel::invites::InviteState;

/// "3 days", "1 hour".
pub(super) fn duration(hours: i64) -> Text {
    let (one, many, count) = if hours >= 24 {
        (Key::InviteDay, Key::InviteDays, (hours + 12) / 24)
    } else {
        (Key::InviteHour, Key::InviteHours, hours)
    };
    match count {
        ..=1 => Text::new(one),
        n => Text::new(many).arg("count", n.to_string()),
    }
}

pub(super) fn hours_label(hours: u32) -> UserText {
    let text = match hours {
        0 => Text::new(Key::InviteNever),
        h => duration(h.into()),
    };
    UserText::new(text.resolve())
}

pub(super) fn uses_label(most: u32) -> UserText {
    match most {
        0 => UserText::new(Text::new(Key::InviteNoLimit).resolve()),
        n => UserText::new(n.to_string()),
    }
}

/// "Made by ann · 1 use · Expires in 7 days"; the maker only when `maker`.
pub(super) fn about(invite: &Invite, state: InviteState, maker: bool) -> String {
    let made = (maker && !invite.made_by.is_empty())
        .then(|| Text::new(Key::InviteMadeBy).arg("name", invite.made_by.clone()));
    let used = match (invite.max_uses, invite.uses) {
        (Some(most), n) => Text::new(Key::InviteUsesOfMax)
            .arg("count", n.to_string())
            .arg("max", most.to_string()),
        (None, 0) => Text::new(Key::InviteNotUsed),
        (None, 1) => Text::new(Key::InviteUse),
        (None, n) => Text::new(Key::InviteUses).arg("count", n.to_string()),
    };
    let ends = match state {
        InviteState::Lasting => Some(Text::new(Key::InviteNeverExpires)),
        InviteState::Until(left) => {
            let when = duration((left + 1800) / 3600).resolve();
            Some(Text::new(Key::InviteExpiresIn).arg("when", when.to_string()))
        }
        // The mark says it.
        InviteState::UsedUp | InviteState::Expired => None,
    };
    let parts = made.into_iter().chain([used]).chain(ends);
    let parts: Vec<String> = parts.map(|t| t.resolve().to_string()).collect();
    parts.join(" \u{b7} ")
}
