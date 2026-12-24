//! The generated names and counts agree with the pinned schema.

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
