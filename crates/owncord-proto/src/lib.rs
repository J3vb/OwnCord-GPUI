//! `owncord-proto` (L0).
//!
//! Owns: Wire types for the OwnCord protocol: `PROTOCOL_EPOCH`, message type
//! enums and error codes generated from OwnCord's `protocol/schema.json`, id
//! newtypes, hand-written payload structs, the `Envelope` with a borrowed raw
//! payload, and vendored fixtures.
//!
//! Never: No I/O, no async, no logging of payloads.
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4. Protocol layer:
//! section 5.
//!
//! The generated part (`build.rs`) comes from `schema/schema.json` at the
//! commit in `schema/OWNCORD_COMMIT`; the payload shapes in [`payloads`] are
//! transcribed from OwnCord's `docs/protocol.md` and `docs/api.md` at that
//! commit and checked against `fixtures/epoch-2/` by `tests/contract.rs`.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

mod envelope;
mod error;
mod ids;
pub mod payloads;

/// Constants generated from the protocol schema. Never edited by hand.
mod generated {
    include!(concat!(env!("OUT_DIR"), "/generated.rs"));
}

pub use envelope::{ClientFrame, Envelope, MAX_SIGN_IN_BYTES, MAX_WS_MESSAGE_BYTES};
pub use error::{DecodeError, DecodeErrorKind, decode_json};
pub use generated::{
    ChatMessageKind, ClientMsgType, CommandDeadline, OWNCORD_COMMIT, PROTOCOL_EPOCH, RestErrorCode,
    ServerMsgType, ServerRestartReason, WsErrorCode, permissions,
};
pub use ids::{
    CategoryId, ChannelId, ClientMessageId, DmRequestId, InvalidClientMessageId, InvalidId,
    MessageId, RequestId, RoleId, SessionId, TagId, UserId, zero_as_none,
};

#[cfg(test)]
mod tests;
