//! Who speaks in the call: the members it knows, this client's own ring and
//! the rings the client is told to light.

use owncord_voice_api::{OutboundSignal, VoiceInboundEvent, VoiceOutputKind};
use tokio::time::Instant;

use super::{EngineTask, Media};

impl EngineTask {
    /// Keeps the speaking rings in step with the call's members and what
    /// they report for themselves.
    pub(super) fn note_members(&mut self, event: &VoiceInboundEvent) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let channel = call.owner.channel;
        let speakers = &mut call.speakers;
        match event {
            VoiceInboundEvent::State(p) if p.channel == channel => speakers.member(p),
            VoiceInboundEvent::State(p) => speakers.left(p.user),
            VoiceInboundEvent::Left { channel: c, user } if *c == channel => speakers.left(*user),
            VoiceInboundEvent::Roster {
                channel: c,
                participants,
            }
            | VoiceInboundEvent::Resync {
                channel: c,
                participants,
                ..
            } if *c == channel => speakers.roster(participants),
            VoiceInboundEvent::Speaking { user, speaking } => {
                speakers.report(*user, *speaking, Instant::now());
            }
            _ => {}
        }
    }

    /// Sends the ring report the call has not heard (`repeat`: the repeat
    /// timer fired), and the call's speakers when this changed them.
    pub(super) async fn ring(&mut self, repeat: bool) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let state = call.ring_state();
        let owner = call.owner;
        if let Some(speaking) = call.ring.update(state, Instant::now(), repeat) {
            self.emit(
                owner,
                VoiceOutputKind::Frame(OutboundSignal::Speak(speaking)),
            )
            .await;
        }
        self.speaking().await;
    }

    /// Tells the client who speaks now, when that changed. Only while in the
    /// room: outside it nobody is heard.
    pub(super) async fn speaking(&mut self) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        if !matches!(call.media, Media::Live { .. }) {
            return;
        }
        let (own, muted) = (call.ring_state(), call.mic_muted());
        let owner = call.owner;
        if let Some(lit) = call.speakers.update(own, muted, Instant::now()) {
            self.emit(owner, VoiceOutputKind::Speaking(lit)).await;
        }
    }
}
