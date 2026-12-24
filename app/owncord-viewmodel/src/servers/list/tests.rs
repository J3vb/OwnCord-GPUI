//! Tests of `server_list`.

use super::*;

#[test]
fn sign_in_state_and_end() {
    let s = SessionId::new(3).unwrap();
    let mut l = ServerList::new();
    assert!(l.signed_in("chat.example", "chat.example", s));
    assert!(!l.signed_in("chat.example", "chat.example", s));
    assert_eq!(l.active().unwrap().badge, ConnectionBadge::Connecting);
    assert!(l.set_user_name(s, "alice"));
    assert!(!l.set_user_name(s, "alice"));
    assert_eq!(l.active().unwrap().user_name.as_deref(), Some("alice"));
    assert!(l.set_state(s, &ConnectionState::Closed));
    assert!(!l.set_state(SessionId::new(4).unwrap(), &ConnectionState::Closed));
    assert_eq!(l.entry(s).unwrap().name.as_ref(), "chat.example");
    assert!(l.entry(SessionId::new(4).unwrap()).is_none());
    assert!(l.session_ended(s));
    assert!(l.entry(s).is_none(), "an ended session has no entry");
    assert!(l.entries().is_empty() && l.active().is_none());

    let ids = [5, 6, 7].map(|n| SessionId::new(n).unwrap());
    for id in ids {
        l.signed_in(&format!("s{}", id.get()), "s", id);
    }
    let active = |l: &ServerList| l.active().and_then(|e| e.session);
    l.activate(ids[1]);
    l.session_ended(ids[0]);
    assert_eq!(active(&l), Some(ids[1]), "another tab closed");
    l.session_ended(ids[1]);
    assert_eq!(active(&l), Some(ids[2]), "the next one takes over");
}

/// The servers of a launch come in any order: the tabs stand in the
/// order of the saved list, and none takes the place of the one shown.
#[test]
fn a_launch_fills_the_tabs_in_the_saved_order() {
    let ids = [1, 2, 3].map(|n| SessionId::new(n).unwrap());
    let order: Vec<Arc<str>> = ["a", "b", "c"].map(Arc::from).to_vec();
    let mut l = ServerList::new();
    l.signed_in_behind("c", "c", ids[2], &order);
    assert_eq!(l.active().unwrap().session, Some(ids[2]));
    l.signed_in_behind("a", "a", ids[0], &order);
    l.signed_in_behind("b", "b", ids[1], &order);
    let keys: Vec<&str> = l.entries().iter().map(|e| &*e.key).collect();
    assert_eq!(keys, ["a", "b", "c"]);
    assert_eq!(l.active().unwrap().session, Some(ids[2]));

    l.wait_for(ids[1]);
    let b = l.entry(ids[1]).unwrap();
    assert_eq!((b.lost, b.reached), (Some(Lost::Dialling), false));
    assert_eq!(l.entry(ids[0]).unwrap().lost, None);
    let dialling = ConnectionState::Connecting {
        attempt: owncord_client::types::AttemptId(1),
    };
    l.set_state(ids[1], &dialling);
    assert_eq!(l.entry(ids[1]).unwrap().lost, Some(Lost::Dialling));
    l.set_state(ids[0], &dialling);
    assert_eq!(l.entry(ids[0]).unwrap().lost, None, "its first sign-in");
}

#[test]
fn an_end_and_a_certificate_show_until_the_session_goes_on() {
    let s = SessionId::new(3).unwrap();
    let mut l = ServerList::new();
    l.signed_in("chat.example", "chat.example", s);
    let epoch = |client, server, min| TerminalReason::EpochUnsupported {
        client,
        server,
        min,
    };
    for (reason, end) in [
        (TerminalReason::AuthFailed, SessionEnd::SignedOut),
        (TerminalReason::SessionReplaced, SessionEnd::Elsewhere),
        (TerminalReason::Banned, SessionEnd::Banned),
        (TerminalReason::SignInTimedOut, SessionEnd::NoAnswer),
        (TerminalReason::Failed, SessionEnd::Failed),
        (epoch(2, 3, 3), SessionEnd::AppTooOld),
        (epoch(3, 2, 2), SessionEnd::ServerTooOld),
        (epoch(2, 0, 0), SessionEnd::Incompatible),
    ] {
        assert!(l.set_state(s, &ConnectionState::Terminal(reason)));
        assert_eq!(l.entry(s).unwrap().ended, Some(end));
    }
    assert!(!l.set_state(s, &ConnectionState::Terminal(epoch(2, 0, 0))));
    // A new session on the server starts over.
    let next = SessionId::new(4).unwrap();
    l.signed_in("chat.example", "chat.example", next);
    assert_eq!(l.active().unwrap().ended, None);
}

#[test]
fn only_a_connection_that_was_up_counts_as_lost() {
    use owncord_client::types::AttemptId;
    let s = SessionId::new(3).unwrap();
    let mut l = ServerList::new();
    l.signed_in("chat.example", "chat.example", s);
    let at = Instant::now();
    let waiting = ConnectionState::Reconnecting {
        failures: 1,
        retry_at: at,
        why: None,
        can_retry_now: true,
    };
    assert!(l.set_state(s, &waiting));
    assert_eq!(l.active().unwrap().lost, None, "never connected yet");
    let mut first = l.clone();
    assert!(first.set_state(s, &ConnectionState::Unreadable { retry_at: at }));
    let e = first.active().unwrap();
    assert_eq!(e.badge, ConnectionBadge::Reconnecting);
    assert_eq!(e.lost, Some(Lost::Unreadable { at }), "said the first time");
    l.set_state(
        s,
        &ConnectionState::Connected {
            attempt: AttemptId(1),
            restart_at: None,
        },
    );
    assert_eq!(l.active().unwrap().lost, None);
    assert!(l.set_state(s, &waiting));
    assert_eq!(
        l.active().unwrap().lost,
        Some(Lost::Waiting {
            at,
            can_retry_now: true
        })
    );
    assert!(l.set_state(
        s,
        &ConnectionState::Connecting {
            attempt: AttemptId(2)
        }
    ));
    assert_eq!(l.active().unwrap().lost, Some(Lost::Dialling));
    assert_eq!(l.active().unwrap().missed, None, "no try failed yet");
    // Why a try failed stays until the next one worked.
    let failed = ConnectionState::Reconnecting {
        failures: 2,
        retry_at: at,
        why: Some(Unreached::Offline),
        can_retry_now: true,
    };
    assert!(l.set_state(s, &failed));
    let attempt = AttemptId(3);
    assert!(l.set_state(s, &ConnectionState::Connecting { attempt }));
    assert_eq!(l.active().unwrap().missed, Some(Unreached::Offline));
    assert!(l.set_state(
        s,
        &ConnectionState::Connected {
            attempt: AttemptId(2),
            restart_at: None,
        }
    ));
    assert_eq!(l.active().unwrap().lost, None);
    assert_eq!(l.active().unwrap().missed, None);
    // An announced restart is said while everything still works.
    assert!(l.set_state(
        s,
        &ConnectionState::Connected {
            attempt: AttemptId(2),
            restart_at: Some(at),
        }
    ));
    let e = l.active().unwrap();
    assert_eq!(e.badge, ConnectionBadge::Connected);
    assert_eq!(e.lost, Some(Lost::Restarting { at }));
    assert!(!e.lost.unwrap().is_offline(), "everything still works");
    l.set_state(s, &waiting);
    // A new session on the server starts over.
    l.signed_in("chat.example", "chat.example", SessionId::new(4).unwrap());
    assert_eq!(l.active().unwrap().lost, None);
}

/// Mentions and direct messages count; a signed-out server's do not, and
/// the sum saturates.
#[test]
fn the_badge_counts_mentions_of_signed_in_servers_and_saturates() {
    let ids = [1, 2, 3].map(|n| SessionId::new(n).unwrap());
    let mut l = ServerList::new();
    assert_eq!(l.unread_badge(), 0);
    for (key, id) in ["a", "b", "c"].into_iter().zip(ids) {
        l.signed_in(key, key, id);
    }
    l.set_unread(ids[0], true, 2);
    l.set_unread(ids[1], true, 5);
    l.set_unread(ids[2], true, 30);
    l.set_direct(ids[2], 10);
    assert_eq!(l.unread_badge(), 47);
    l.session_ended(ids[2]);
    assert_eq!(l.unread_badge(), 7, "signed out: not counted");
    l.set_unread(ids[0], true, u32::MAX);
    assert_eq!(l.unread_badge(), u32::MAX, "saturates");
}
