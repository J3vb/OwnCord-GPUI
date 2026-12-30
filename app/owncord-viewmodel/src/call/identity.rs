//! What the shield next to somebody in the user's call says (UI-67): how
//! far their identity is trusted there.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/peerVerification.ts`.

use std::sync::Arc;

use owncord_client::types::{
    CallStatus, ChannelId, PeerSecurity, PeerTrust, SessionId, TrustedKey, UserId,
};

/// What a shield stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShieldKind {
    /// The user's own: the number the others see for them.
    Own,
    /// The same key as before.
    Verified,
    /// The first key seen for them.
    FirstSight,
    /// A key not seen before, which the user has not confirmed.
    Changed,
    /// A new key there is no room for: no sound until it is trusted.
    Blocked,
    /// No key, or one that does not check out: no sound, and nothing to
    /// trust.
    Unverified,
    /// The saved keys could not be read or written.
    Unknown,
}

/// The shield of somebody in the user's call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shield {
    /// What it stands for.
    pub kind: ShieldKind,
    /// The safety number to compare.
    pub safety_number: Option<Arc<str>>,
    /// They speak, and their sound does not decrypt.
    pub not_decrypted: bool,
}

/// What a click on a shield opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShieldOpens {
    /// The keys trusted for them.
    Keys,
    /// The question whether to trust the new key.
    Warning,
}

impl ShieldKind {
    /// What a click opens, if anything.
    pub fn opens(self) -> Option<ShieldOpens> {
        match self {
            Self::Verified | Self::FirstSight | Self::Changed => Some(ShieldOpens::Keys),
            Self::Blocked => Some(ShieldOpens::Warning),
            Self::Own | Self::Unverified | Self::Unknown => None,
        }
    }
}

fn kind(trust: PeerTrust) -> ShieldKind {
    match trust {
        PeerTrust::Verified => ShieldKind::Verified,
        PeerTrust::FirstSight => ShieldKind::FirstSight,
        PeerTrust::NewDevice => ShieldKind::Changed,
        PeerTrust::Blocked => ShieldKind::Blocked,
        PeerTrust::StoreFailed => ShieldKind::Unknown,
        _ => ShieldKind::Unverified,
    }
}

/// Everybody's identity in the user's call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallIdentity {
    channel: Option<ChannelId>,
    own: Option<Arc<str>>,
    peers: Arc<std::collections::BTreeMap<UserId, PeerSecurity>>,
    not_decrypted: Arc<[UserId]>,
}

impl CallIdentity {
    /// Of the call `status` holds on `session`; empty without one.
    pub(crate) fn of(status: &CallStatus, session: SessionId) -> Self {
        match status {
            CallStatus::Held { owner, media, .. } if owner.session_id == session => Self {
                channel: Some(owner.channel),
                own: media.own_safety.clone(),
                peers: Arc::clone(&media.peers),
                not_decrypted: Arc::clone(&media.not_decrypted),
            },
            _ => Self::default(),
        }
    }

    /// The call's channel.
    pub fn channel(&self) -> Option<ChannelId> {
        self.channel
    }

    /// What is known about `user`'s key.
    pub fn peer(&self, user: UserId) -> Option<&PeerSecurity> {
        self.peers.get(&user)
    }

    /// The shield of `user`, once their key was checked or their sound does
    /// not decrypt; `me` is the user.
    pub fn shield(&self, user: UserId, me: Option<UserId>) -> Option<Shield> {
        if me == Some(user) {
            return self.own.clone().map(|own| Shield {
                kind: ShieldKind::Own,
                safety_number: Some(own),
                not_decrypted: false,
            });
        }
        let not_decrypted = self.not_decrypted.contains(&user);
        match self.peers.get(&user) {
            Some(p) => Some(Shield {
                kind: kind(p.trust),
                safety_number: p.safety_number.clone(),
                not_decrypted,
            }),
            // Their key never came.
            None => not_decrypted.then_some(Shield {
                kind: ShieldKind::Unverified,
                safety_number: None,
                not_decrypted,
            }),
        }
    }
}

/// One key in the list of trusted keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyLine {
    /// The key and its safety number.
    pub key: TrustedKey,
    /// They use it in the call now.
    pub in_call: bool,
    /// The user can confirm it: it is the one in the call, and new.
    pub confirm: bool,
    /// The user can forget it: not in the call, and not the only one.
    pub forget: bool,
}

/// The rows for `keys`, whose owner uses `in_call` now.
pub fn key_lines(keys: Vec<TrustedKey>, in_call: Option<&str>) -> Vec<KeyLine> {
    let more = keys.len() > 1;
    keys.into_iter()
        .map(|key| {
            let used = in_call == Some(&*key.key);
            KeyLine {
                in_call: used,
                confirm: used && !key.confirmed,
                forget: more && !used,
                key,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shield_opens_what_can_be_done_about_it() {
        use ShieldOpens::{Keys, Warning};
        for (trust, opens) in [
            (PeerTrust::Verified, Some(Keys)),
            (PeerTrust::FirstSight, Some(Keys)),
            (PeerTrust::NewDevice, Some(Keys)),
            (PeerTrust::Blocked, Some(Warning)),
            (PeerTrust::Unverified, None),
            (PeerTrust::StoreFailed, None),
        ] {
            assert_eq!(kind(trust).opens(), opens, "{trust:?}");
        }
    }

    #[test]
    fn only_the_new_key_in_the_call_is_confirmed_and_never_the_last_forgotten() {
        let key = |k: &str, confirmed| TrustedKey {
            key: Arc::from(k),
            safety_number: Arc::from(k),
            confirmed,
        };
        let offers = |keys, in_call| {
            key_lines(keys, in_call)
                .iter()
                .map(|l| (l.in_call, l.confirm, l.forget))
                .collect::<Vec<_>>()
        };
        let three = || vec![key("c", false), key("b", false), key("a", true)];
        assert_eq!(
            offers(three(), Some("c")),
            [
                (true, true, false),
                (false, false, true),
                (false, false, true)
            ]
        );
        assert_eq!(
            offers(vec![key("a", true)], Some("a")),
            [(true, false, false)]
        );
        assert_eq!(offers(vec![key("a", true)], None), [(false, false, false)]);
    }
}
