//! What to say when the server refuses an action (section 5.6).

use owncord_client::types::WsErrorCode;

use crate::Key;

/// The words for a refusal with `code`: the action's own for that code,
/// else the ones shared by every action, else the action's `general`
/// sentence.
#[must_use]
pub fn refusal(code: Option<WsErrorCode>, own: &[(WsErrorCode, Key)], general: Key) -> Key {
    let Some(code) = code else {
        return general;
    };
    (own.iter().find(|(c, _)| *c == code).map(|(_, key)| *key))
        .or_else(|| shared(code))
        .unwrap_or(general)
}

fn shared(code: WsErrorCode) -> Option<Key> {
    (code == WsErrorCode::RateLimited).then_some(Key::ErrorRateLimited)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_actions_words_go_before_the_shared_ones() {
        let limited = Some(WsErrorCode::RateLimited);
        let own = [(WsErrorCode::RateLimited, Key::SendFailRateLimited)];
        assert_eq!(
            refusal(limited, &own, Key::SendFailRejected),
            Key::SendFailRateLimited
        );
        assert_eq!(
            refusal(limited, &[], Key::ThreadEditFailed),
            Key::ErrorRateLimited
        );
        let other = Some(WsErrorCode::Forbidden);
        assert_eq!(
            refusal(other, &own, Key::SendFailRejected),
            Key::SendFailRejected
        );
        assert_eq!(
            refusal(None, &own, Key::SendFailRejected),
            Key::SendFailRejected
        );
    }
}
