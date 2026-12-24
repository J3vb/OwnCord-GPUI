//! Id newtypes (docs/architecture/04-state.md section 4.2).
//!
//! Wire ids are positive JSON integers that fit `i64`. Every id type refuses
//! zero and negative values when decoded, so a reducer never meets an id that
//! cannot name anything. Where the protocol uses `0` for "none" (a read
//! pointer with no read state, a channel with no category), the payload field
//! is an `Option` decoded with [`zero_as_none`].
//!
//! Local identities that never travel on the wire as numbers (`SessionId`,
//! `RequestId`) live here too, because every layer that tags data with them
//! (core, voice-api, client, view models) can name this crate.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::num::NonZeroU64;

/// Why a value is not a valid id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("an id must be a positive 64-bit integer")]
pub struct InvalidId;

macro_rules! wire_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(i64);

        impl $name {
            /// Wraps a positive id; `None` for zero or a negative value.
            pub const fn new(raw: i64) -> Option<Self> {
                if raw > 0 { Some(Self(raw)) } else { None }
            }

            /// The id as the wire carries it.
            pub const fn get(self) -> i64 {
                self.0
            }
        }

        impl TryFrom<i64> for $name {
            type Error = InvalidId;
            fn try_from(raw: i64) -> Result<Self, InvalidId> {
                Self::new(raw).ok_or(InvalidId)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.0)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_i64(self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let raw = i64::deserialize(d)?;
                Self::new(raw).ok_or_else(|| {
                    serde::de::Error::custom(concat!(stringify!($name), " must be positive"))
                })
            }
        }
    };
}

wire_id!(
    /// A user (account) id.
    UserId
);
wire_id!(
    /// A channel id: guild channels, DMs and threads share one id space.
    ChannelId
);
wire_id!(
    /// A message id.
    MessageId
);
wire_id!(
    /// A role id.
    RoleId
);
wire_id!(
    /// A channel category id.
    CategoryId
);
wire_id!(
    /// A forum tag id.
    TagId
);
wire_id!(
    /// A DM message request id (`message_requests` row; `dm_request`,
    /// `GET /api/v1/dm-requests`).
    DmRequestId
);

/// Decodes an optional id where the wire uses `0` (or `null`, or nothing) for
/// "none". Negative values are refused.
pub fn zero_as_none<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: TryFrom<i64, Error = InvalidId>,
{
    match Option::<i64>::deserialize(d)? {
        None | Some(0) => Ok(None),
        Some(raw) => T::try_from(raw)
            .map(Some)
            .map_err(|_| serde::de::Error::custom("an id must not be negative")),
    }
}

/// One sign-in to a (server, account): a process-wide generation counter
/// (section 3.4). Every delta, request result, mailbox key and voice output
/// carries it; anything tagged with a session that is no longer live is
/// dropped. Minted only by the client's session registry.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(NonZeroU64);

impl SessionId {
    /// Wraps a generation number; `None` for zero.
    pub const fn new(generation: u64) -> Option<Self> {
        match NonZeroU64::new(generation) {
            Some(n) => Some(Self(n)),
            None => None,
        }
    }

    /// The generation number.
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

impl fmt::Debug for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SessionId({})", self.0)
    }
}

/// The envelope `id` of a client request, echoed by direct replies and
/// errors. Always a UUID (the protocol's "client-generated UUID"); minted by
/// the session from random bytes, parsed from replies.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestId(uuid::Uuid);

impl RequestId {
    /// Wraps 16 random bytes as a version 4 UUID (the caller supplies the
    /// randomness, so this crate needs no RNG).
    pub fn from_random_bytes(bytes: [u8; 16]) -> Self {
        Self(uuid::Builder::from_random_bytes(bytes).into_uuid())
    }

    /// Parses an envelope `id`; `None` unless it is a UUID.
    pub fn parse(wire: &str) -> Option<Self> {
        uuid::Uuid::try_parse(wire).ok().map(Self)
    }
}

impl fmt::Debug for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RequestId({})", self.0.hyphenated())
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0.hyphenated(), f)
    }
}

impl Serialize for RequestId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&self.0.hyphenated())
    }
}

/// `client_message_id` of a retry-safe create: exactly
/// `<13-digit Unix milliseconds>:<lowercase UUID v4>` (50 characters), minted
/// once per logical message and never re-minted (section 4.6).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClientMessageId {
    millis: u64,
    uuid: uuid::Uuid,
}

/// Why a `client_message_id` was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidClientMessageId {
    /// The time is not 13 decimal digits.
    #[error("the time part must be 13 decimal digits")]
    BadTime,
    /// The id part is not a lowercase hyphenated UUID version 4.
    #[error("the id part must be a lowercase UUID v4")]
    BadUuid,
    /// The separator or the overall length is wrong.
    #[error("expected <13-digit ms>:<uuid v4>")]
    BadShape,
}

impl ClientMessageId {
    /// Smallest and largest time the 13-digit form can hold.
    const MIN_MILLIS: u64 = 1_000_000_000_000;
    const MAX_MILLIS: u64 = 9_999_999_999_999;

    /// Builds an id from a time and 16 random bytes. `None` when the time
    /// does not have exactly 13 digits (before 2001-09-09 or after year 2286).
    pub fn new(millis: u64, random: [u8; 16]) -> Option<Self> {
        (Self::MIN_MILLIS..=Self::MAX_MILLIS)
            .contains(&millis)
            .then(|| Self {
                millis,
                uuid: uuid::Builder::from_random_bytes(random).into_uuid(),
            })
    }

    /// Parses the wire form strictly.
    pub fn parse(wire: &str) -> Result<Self, InvalidClientMessageId> {
        let (time, id) = wire
            .split_once(':')
            .ok_or(InvalidClientMessageId::BadShape)?;
        if wire.len() != 50 {
            return Err(InvalidClientMessageId::BadShape);
        }
        if time.len() != 13 || !time.bytes().all(|b| b.is_ascii_digit()) {
            return Err(InvalidClientMessageId::BadTime);
        }
        let millis: u64 = time.parse().map_err(|_| InvalidClientMessageId::BadTime)?;
        if millis < Self::MIN_MILLIS {
            return Err(InvalidClientMessageId::BadTime);
        }
        let is_lower = id.bytes().all(|b| !b.is_ascii_uppercase());
        let uuid = uuid::Uuid::try_parse(id).map_err(|_| InvalidClientMessageId::BadUuid)?;
        if !is_lower || id.len() != 36 || uuid.get_version_num() != 4 {
            return Err(InvalidClientMessageId::BadUuid);
        }
        Ok(Self { millis, uuid })
    }

    /// The embedded time in Unix milliseconds.
    pub const fn millis(self) -> u64 {
        self.millis
    }
}

impl fmt::Display for ClientMessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:013}:{}", self.millis, self.uuid.hyphenated())
    }
}

impl fmt::Debug for ClientMessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ClientMessageId({self})")
    }
}

impl Serialize for ClientMessageId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ClientMessageId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_refuse_zero_and_negative() {
        assert!(UserId::new(0).is_none());
        assert!(UserId::new(-5).is_none());
        assert_eq!(UserId::new(7).map(UserId::get), Some(7));
        assert!(serde_json::from_str::<ChannelId>("0").is_err());
        assert!(serde_json::from_str::<ChannelId>("-1").is_err());
        assert!(serde_json::from_str::<ChannelId>("\"5\"").is_err());
        assert!(serde_json::from_str::<ChannelId>("1.5").is_err());
        assert_eq!(
            serde_json::from_str::<ChannelId>("5").ok(),
            ChannelId::new(5)
        );
    }

    #[test]
    fn zero_means_none_where_the_wire_says_so() {
        #[derive(Deserialize)]
        struct T {
            #[serde(default, deserialize_with = "zero_as_none")]
            v: Option<MessageId>,
        }
        let none: T = serde_json::from_str(r#"{"v":0}"#).unwrap();
        assert!(none.v.is_none());
        let null: T = serde_json::from_str(r#"{"v":null}"#).unwrap();
        assert!(null.v.is_none());
        let absent: T = serde_json::from_str("{}").unwrap();
        assert!(absent.v.is_none());
        let some: T = serde_json::from_str(r#"{"v":9}"#).unwrap();
        assert_eq!(some.v, MessageId::new(9));
        assert!(serde_json::from_str::<T>(r#"{"v":-9}"#).is_err());
    }

    #[test]
    fn client_message_id_round_trips_and_is_strict() {
        let id = ClientMessageId::new(1_773_484_200_000, [7; 16]).unwrap();
        let wire = id.to_string();
        assert_eq!(wire.len(), 50);
        assert_eq!(ClientMessageId::parse(&wire), Ok(id));
        let doc = "1773484200000:3f2b8a52-6d1c-4a0e-9f4b-0c7d5e1a2b34";
        assert_eq!(
            ClientMessageId::parse(doc).map(ClientMessageId::millis),
            Ok(1_773_484_200_000)
        );
        for bad in [
            "",
            "1773484200000",
            "177348420000:3f2b8a52-6d1c-4a0e-9f4b-0c7d5e1a2b34",
            "1773484200000:3F2B8A52-6D1C-4A0E-9F4B-0C7D5E1A2B34",
            "1773484200000:3f2b8a52-6d1c-1a0e-9f4b-0c7d5e1a2b34",
            "1773484200000-3f2b8a52-6d1c-4a0e-9f4b-0c7d5e1a2b34",
            "+773484200000:3f2b8a52-6d1c-4a0e-9f4b-0c7d5e1a2b34",
        ] {
            assert!(ClientMessageId::parse(bad).is_err(), "{bad}");
        }
        assert!(ClientMessageId::new(999, [0; 16]).is_none());
    }

    #[test]
    fn request_id_is_a_v4_uuid() {
        let id = RequestId::from_random_bytes([0xab; 16]);
        let wire = id.to_string();
        assert_eq!(RequestId::parse(&wire), Some(id));
        assert!(RequestId::parse("not-a-uuid").is_none());
        assert_eq!(serde_json::to_string(&id).unwrap(), format!("\"{wire}\""));
    }
}
