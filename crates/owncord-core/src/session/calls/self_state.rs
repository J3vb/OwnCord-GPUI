//! The user's own mute and deafen, as last written to the server.

use std::time::Duration;

use owncord_proto::{RequestId, WsErrorCode};

use crate::session::{Task, VoiceSignal, new_request_id};

/// What a user is in voice by their own choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfState {
    /// `voice_mute`.
    Muted,
    /// `voice_deafen`.
    Deafened,
}

/// The last frame of each, until it is refused.
#[derive(Debug, Default)]
pub(super) struct SelfFrames(Vec<(SelfState, RequestId)>);

impl Task {
    /// The id for a new frame about `state`.
    pub(in crate::session) fn self_state_request(&mut self, state: SelfState) -> RequestId {
        let request = new_request_id();
        let frames = &mut self.desk.self_frames.0;
        frames.retain(|(of, _)| *of != state);
        frames.push((state, request));
        request
    }

    /// The frame `request` was refused: says so when it is the last one about
    /// the mute or the deafen.
    pub(in crate::session) fn self_state_refused(
        &mut self,
        request: RequestId,
        code: Option<WsErrorCode>,
        retry_after: Option<Duration>,
    ) {
        let frames = &mut self.desk.self_frames.0;
        if let Some(at) = frames.iter().position(|(_, r)| *r == request) {
            let (state, _) = frames.remove(at);
            self.voice(VoiceSignal::SelfStateRefused {
                state,
                code,
                retry_after,
            });
        }
    }
}
