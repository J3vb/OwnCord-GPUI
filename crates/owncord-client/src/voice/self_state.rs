//! The user's own mute or deafen that the server did not take.

use std::time::Duration;

use owncord_core::SelfState;
use owncord_proto::WsErrorCode;
use tokio::time::Instant;

use super::{SELF_FRAME_WINDOW, State, VoiceOrchestrator};

/// So often a frame that failed on the server goes again.
const TRIES: u8 = 3;

impl VoiceOrchestrator {
    /// The server's row counts again, not the frame. Where they differ from
    /// what the user wants, the value of then goes once more: always over the
    /// rate limit, and a few times after a failure. Any other refusal stands
    /// (a moderator's mute is not the user's to lift).
    pub(super) fn self_state_refused(
        st: &mut State,
        state: SelfState,
        code: Option<WsErrorCode>,
        retry_after: Option<Duration>,
    ) {
        match state {
            SelfState::Muted => st.told.muted = None,
            SelfState::Deafened => st.told.deafened = None,
        }
        match code {
            Some(WsErrorCode::RateLimited) => {}
            None | Some(WsErrorCode::Internal | WsErrorCode::RequestTimeout)
                if st.told.failures < TRIES =>
            {
                st.told.failures += 1;
            }
            _ => return,
        }
        let wait = retry_after.unwrap_or_default().max(SELF_FRAME_WINDOW);
        let at = Instant::now() + wait;
        st.self_due = Some(st.self_due.map_or(at, |due| due.min(at)));
    }
}
