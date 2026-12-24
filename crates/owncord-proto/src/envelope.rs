//! The frame envelope (docs/architecture/05-protocol.md section 5.2).
//!
//! A server frame is parsed once into [`Envelope`], which borrows the type and
//! keeps the payload as raw JSON; the payload is decoded by type afterwards
//! with [`Envelope::decode`]. Outbound frames are built from typed payloads
//! only, as [`ClientFrame`].

use crate::error::{DecodeError, DecodeErrorKind};
use crate::ids::RequestId;
use crate::payloads::{ClientPayload, ServerPayload};
use crate::{ClientMsgType, ServerMsgType};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::borrow::Cow;
use std::fmt;

/// Largest WebSocket message the client accepts (NET-3, section 5.2). The
/// transport refuses bigger messages before anything is parsed.
pub const MAX_WS_MESSAGE_BYTES: usize = 2 * 1024 * 1024;

/// Largest `ready` or `auth_ok` accepted: `ready` names every member, role
/// and channel of the server, so it grows with the server.
pub const MAX_SIGN_IN_BYTES: usize = 32 * 1024 * 1024;

/// One server-to-client frame, parsed once with the payload left raw.
#[derive(Clone, Copy)]
pub struct Envelope<'a> {
    /// The `type` string as sent.
    pub kind: &'a str,
    /// The envelope `id` of a direct reply, when it is a UUID this client
    /// could have sent.
    pub id: Option<RequestId>,
    /// The broadcast sequence number, when the frame is sequenced.
    pub seq: Option<u64>,
    /// The per-connection count of sequenced frames, when the server sends it.
    pub cseq: Option<u64>,
    /// The raw payload; `null` when the frame had none (`pong`).
    pub payload: &'a RawValue,
}

#[derive(Deserialize)]
struct WireEnvelope<'a> {
    #[serde(rename = "type", borrow)]
    kind: &'a str,
    #[serde(default, borrow)]
    id: Option<Cow<'a, str>>,
    #[serde(default)]
    seq: Option<u64>,
    #[serde(default)]
    cseq: Option<u64>,
    #[serde(default, borrow)]
    payload: Option<&'a RawValue>,
}

impl<'a> Envelope<'a> {
    /// Parses a frame. Unknown envelope keys are ignored. Refuses text above
    /// [`MAX_WS_MESSAGE_BYTES`] unless it is a `ready` or `auth_ok` of at
    /// most [`MAX_SIGN_IN_BYTES`].
    pub fn parse(text: &'a str) -> Result<Self, DecodeError> {
        let too_large = || DecodeError::new("envelope", DecodeErrorKind::TooLarge, "");
        if text.len() > MAX_SIGN_IN_BYTES {
            return Err(too_large());
        }
        let wire: WireEnvelope<'a> = crate::error::decode_str("envelope", text)?;
        if text.len() > MAX_WS_MESSAGE_BYTES
            && !matches!(
                ServerMsgType::from_wire(wire.kind),
                Some(ServerMsgType::Ready | ServerMsgType::AuthOk)
            )
        {
            return Err(too_large());
        }
        Ok(Self {
            kind: wire.kind,
            id: wire.id.as_deref().and_then(RequestId::parse),
            seq: wire.seq,
            cseq: wire.cseq,
            payload: wire.payload.unwrap_or(RawValue::NULL),
        })
    }

    /// The generated type; `None` for a type this build does not know
    /// (counted and ignored by the caller, section 4.3).
    pub fn server_type(&self) -> Option<ServerMsgType> {
        ServerMsgType::from_wire(self.kind)
    }

    /// Decodes the payload as `T`. Refuses a frame whose type is not
    /// `T::TYPE`, so a payload is never read as the wrong shape.
    pub fn decode<T: ServerPayload>(&self) -> Result<T, DecodeError> {
        if self.kind != T::TYPE.as_str() {
            return Err(DecodeError::new(
                T::TYPE.as_str(),
                DecodeErrorKind::WrongType,
                "",
            ));
        }
        decode_payload(T::TYPE.as_str(), self.payload)
    }

    /// Size of the raw payload in bytes, for logs and counters.
    pub fn payload_len(&self) -> usize {
        self.payload.get().len()
    }
}

/// Decodes a raw payload. A frame without a payload decodes like `{}`.
fn decode_payload<T: DeserializeOwned>(kind: &str, raw: &RawValue) -> Result<T, DecodeError> {
    let text = match raw.get() {
        "null" => "{}",
        other => other,
    };
    crate::error::decode_str(kind, text)
}

impl fmt::Debug for Envelope<'_> {
    /// Type, sequence numbers and size only: never the payload (LOG-3).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Envelope")
            .field("kind", &self.kind)
            .field("id", &self.id)
            .field("seq", &self.seq)
            .field("cseq", &self.cseq)
            .field("payload_len", &self.payload_len())
            .finish()
    }
}

/// An outbound frame: `{"type", "id"?, "payload"}`, built only from a typed
/// payload (section 5.2).
#[derive(Serialize)]
pub struct ClientFrame<'a, T: ClientPayload> {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<RequestId>,
    payload: &'a T,
}

impl<'a, T: ClientPayload> ClientFrame<'a, T> {
    /// A frame for `payload` with an optional request id.
    pub fn new(id: Option<RequestId>, payload: &'a T) -> Self {
        Self {
            kind: T::TYPE.as_str(),
            id,
            payload,
        }
    }

    /// The frame's message type.
    pub fn msg_type(&self) -> ClientMsgType {
        T::TYPE
    }

    /// Serialises the frame to the text sent on the socket.
    pub fn to_json(&self) -> Result<String, DecodeError> {
        serde_json::to_string(self)
            .map_err(|_| DecodeError::new(T::TYPE.as_str(), DecodeErrorKind::Encode, ""))
    }
}

impl<T: ClientPayload> fmt::Debug for ClientFrame<'_, T> {
    /// Type and id only: payloads may hold secrets or content (LOG-3).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientFrame")
            .field("kind", &self.kind)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payloads::{ChatMessage, Ping, Pong};

    #[test]
    fn parses_frame_with_unknown_keys_and_borrows_payload() {
        let raw = r#"{"type":"chat_message","seq":7,"cseq":1,"payload":{"x":1},"extra":true}"#;
        let env = Envelope::parse(raw).unwrap();
        assert_eq!(env.seq, Some(7));
        assert_eq!(env.cseq, Some(1));
        assert_eq!(env.server_type(), Some(ServerMsgType::ChatMessage));
        assert_eq!(env.payload.get(), r#"{"x":1}"#);
        assert!(env.decode::<ChatMessage>().is_err());
    }

    #[test]
    fn pong_without_payload_decodes() {
        let env = Envelope::parse(r#"{"type":"pong"}"#).unwrap();
        assert_eq!(env.server_type(), Some(ServerMsgType::Pong));
        assert!(env.decode::<Pong>().is_ok());
    }

    #[test]
    fn decode_refuses_wrong_type() {
        let env = Envelope::parse(r#"{"type":"pong","payload":{}}"#).unwrap();
        let err = env.decode::<ChatMessage>().unwrap_err();
        assert_eq!(err.kind(), DecodeErrorKind::WrongType);
    }

    #[test]
    fn non_uuid_id_is_dropped_and_unknown_type_is_kept() {
        let env = Envelope::parse(r#"{"type":"brand_new","id":"abc","payload":{}}"#).unwrap();
        assert!(env.id.is_none());
        assert!(env.server_type().is_none());
        assert_eq!(env.kind, "brand_new");
    }

    #[test]
    fn a_large_server_signs_in() {
        let frame = |kind: &str, bytes: usize| {
            format!(r#"{{"type":"{kind}","payload":"{}"}}"#, "a".repeat(bytes))
        };
        for kind in ["ready", "auth_ok"] {
            let text = frame(kind, MAX_WS_MESSAGE_BYTES);
            assert_eq!(Envelope::parse(&text).unwrap().kind, kind);
            let text = frame(kind, MAX_SIGN_IN_BYTES);
            assert_eq!(
                Envelope::parse(&text).unwrap_err().kind(),
                DecodeErrorKind::TooLarge
            );
        }
    }

    #[test]
    fn oversize_and_malformed_frames_are_refused() {
        let big = format!(
            r#"{{"type":"pong","payload":"{}"}}"#,
            "a".repeat(MAX_WS_MESSAGE_BYTES)
        );
        assert_eq!(
            Envelope::parse(&big).unwrap_err().kind(),
            DecodeErrorKind::TooLarge
        );
        for bad in [
            "",
            "[]",
            "{}",
            r#"{"type":5}"#,
            r#"{"type":"pong","seq":-1}"#,
        ] {
            assert!(Envelope::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn deep_nesting_is_refused_not_overflowed() {
        let deep = format!(
            r#"{{"type":"pong","payload":{}{}}}"#,
            "[".repeat(10_000),
            "]".repeat(10_000)
        );
        // The raw payload is skipped, not built; decoding it is refused.
        if let Ok(env) = Envelope::parse(&deep) {
            assert!(env.decode::<Pong>().is_err());
            let as_value: Result<serde_json::Value, _> =
                crate::error::decode_str("t", env.payload.get());
            assert_eq!(as_value.unwrap_err().kind(), DecodeErrorKind::TooDeep);
        }
    }

    #[test]
    fn client_frame_shape() {
        let frame = ClientFrame::new(None, &Ping {});
        assert_eq!(frame.to_json().unwrap(), r#"{"type":"ping","payload":{}}"#);
        let id = RequestId::from_random_bytes([1; 16]);
        let json = ClientFrame::new(Some(id), &Ping {}).to_json().unwrap();
        assert_eq!(
            json,
            format!(r#"{{"type":"ping","id":"{id}","payload":{{}}}}"#)
        );
    }

    #[test]
    fn debug_never_prints_payload() {
        let env =
            Envelope::parse(r#"{"type":"chat_message","payload":{"content":"sentinel-xyz"}}"#)
                .unwrap();
        let text = format!("{env:?}");
        assert!(!text.contains("sentinel-xyz"), "{text}");
        assert!(text.contains("payload_len"));
    }
}
