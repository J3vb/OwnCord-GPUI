//! `owncord-proto` (L0).
//!
//! Owns: Wire types for the OwnCord protocol: `PROTOCOL_EPOCH`, message type
//! enums and error codes generated from OwnCord's `protocol/schema.json`, id
//! newtypes, hand-written payload structs, the `Envelope` with a borrowed raw
//! payload, and vendored fixtures.
//!
//! Never: No I/O, no async, no logging of payloads.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4. Protocol layer:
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
    ServerMsgType, ServerRestartReason, WsErrorCode,
};
pub use ids::{
    CategoryId, ChannelId, ClientMessageId, DmRequestId, InvalidClientMessageId, InvalidId,
    MessageId, RequestId, RoleId, SessionId, TagId, UserId, zero_as_none,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_names_round_trip() {
        for t in ClientMsgType::ALL {
            assert_eq!(ClientMsgType::from_wire(t.as_str()), Some(*t));
        }
        for t in ServerMsgType::ALL {
            assert_eq!(ServerMsgType::from_wire(t.as_str()), Some(*t));
        }
        for c in WsErrorCode::ALL {
            assert_eq!(WsErrorCode::from_wire(c.as_str()), Some(*c));
        }
        for c in RestErrorCode::ALL {
            assert_eq!(RestErrorCode::from_wire(c.as_str()), Some(*c));
        }
    }

    #[test]
    fn schema_counts_at_the_pinned_commit() {
        // Section 5.1: 44 client-to-server and 78 server-to-client types.
        assert_eq!(ClientMsgType::ALL.len(), 44);
        assert_eq!(ServerMsgType::ALL.len(), 78);
        assert_eq!(PROTOCOL_EPOCH, 2);
        assert_eq!(OWNCORD_COMMIT.len(), 40);
    }

    #[test]
    fn generated_facts() {
        assert_eq!(ClientMsgType::Auth.as_str(), "auth");
        assert_eq!(ClientMsgType::Auth.deadline(), CommandDeadline::Handshake);
        assert_eq!(ClientMsgType::ThreadCreate.capability(), Some("threads"));
        assert_eq!(ClientMsgType::ChatSend.capability(), None);
        assert!(ServerMsgType::ChatMessage.carries_content());
        assert!(!ServerMsgType::Pong.carries_content());
        assert_eq!(
            WsErrorCode::from_wire("protocol_epoch_unsupported"),
            Some(WsErrorCode::ProtocolEpochUnsupported)
        );
        assert_eq!(
            ServerRestartReason::from_wire("update_aborted"),
            Some(ServerRestartReason::UpdateAborted)
        );
        assert_eq!(ChatMessageKind::PinAdd.to_string(), "pin_add");
    }
}
