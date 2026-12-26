//! The E2EE machine of the call: what it is told and what its actions do to
//! the room. A failure ends the call.

use owncord_proto::UserId;
use owncord_voice_api::{
    DisconnectReason, E2eeFailure, EngineState, VoiceError, VoiceInboundEvent, VoiceOutputKind,
};

use super::{EngineTask, Media, now};
use crate::e2ee::{Action, Input};

impl EngineTask {
    /// The machine inputs of one signalling event for the current call.
    pub(super) fn inputs(&self, event: VoiceInboundEvent) -> Vec<Input> {
        let Some(channel) = self.call.as_ref().map(|c| c.owner.channel) else {
            return Vec::new();
        };
        let users = |list: Vec<owncord_voice_api::VoiceParticipant>| -> Vec<UserId> {
            list.into_iter().map(|p| p.user).collect()
        };
        match event {
            VoiceInboundEvent::State(p) if p.channel == channel => vec![Input::PeerJoined(p.user)],
            // In another channel: no longer in this call.
            VoiceInboundEvent::State(p) => vec![Input::PeerLeft(p.user)],
            VoiceInboundEvent::Left { channel: c, user } if c == channel => {
                vec![Input::PeerLeft(user)]
            }
            VoiceInboundEvent::Roster {
                channel: c,
                participants,
            } if c == channel => vec![Input::Roster(users(participants))],
            VoiceInboundEvent::Resync {
                channel: c,
                participants,
                announces,
                lost,
            } if c == channel => vec![Input::Resync {
                roster: users(participants),
                announces,
                lost,
            }],
            VoiceInboundEvent::Announce(a) => vec![Input::Announce(a)],
            VoiceInboundEvent::Offer(o) => vec![Input::Offer(o)],
            // Token, moves and server-side ends are the orchestrator's: it
            // answers them with Connect or Disconnect.
            _ => Vec::new(),
        }
    }

    pub(super) async fn feed(&mut self, input: Input) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let actions = call.machine.handle(now(), input);
        self.apply(actions).await;
    }

    /// Carries out the machine's actions in order. A key the room refuses,
    /// or a `Failed`, ends the call (E2E-5).
    async fn apply(&mut self, actions: Vec<Action>) {
        for action in actions {
            let Some(call) = self.call.as_mut() else {
                return;
            };
            let owner = call.owner;
            match action {
                Action::Send(frame) => self.emit(owner, VoiceOutputKind::Frame(frame)).await,
                Action::SetKey {
                    slot,
                    material,
                    send,
                } => {
                    let applied = match &call.media {
                        Media::Live { room, .. } => {
                            let ok = room.set_key(slot, material.expose());
                            if ok && send {
                                room.send_with(slot);
                            }
                            ok
                        }
                        _ => true,
                    };
                    *call.key_mut(slot) = Some(material);
                    if send {
                        call.send = slot;
                    }
                    if !applied {
                        return self.fail_closed(E2eeFailure::NoRoomKey).await;
                    }
                }
                Action::SendWith(slot) => {
                    call.send = slot;
                    if let Media::Live { room, .. } = &call.media {
                        room.send_with(slot);
                    }
                }
                Action::ClearKeys => call.keys = [None, None],
                Action::Secured => {
                    self.set_secured(true).await;
                    self.join_if_due();
                }
                Action::Unsecured => {
                    tracing::warn!(target: "owncord_voice", "no new key after somebody left: nothing is sent");
                    self.set_secured(false).await;
                }
                Action::Peer(peer) => self.emit(owner, VoiceOutputKind::Peer(peer)).await,
                Action::PeerGone(user) => {
                    self.emit(owner, VoiceOutputKind::PeerGone(user)).await;
                }
                Action::Refused { why, .. } => {
                    tracing::warn!(target: "owncord_voice", ?why, "offer refused");
                }
                Action::WaitsFor(user) => {
                    self.emit(owner, VoiceOutputKind::WaitsFor(user)).await;
                }
                Action::Failed(why) => return self.fail_closed(why).await,
                Action::HolderRefused(peer) => {
                    return self.fail_secure(VoiceError::HolderRefused(peer)).await;
                }
            }
        }
    }

    /// Notes whether the call has a key to send with. A live room sends this
    /// client's media only while it does.
    async fn set_secured(&mut self, secured: bool) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        call.secured = secured;
        let owner = call.owner;
        if let Media::Live {
            room, restoring, ..
        } = &call.media
        {
            room.hold(!secured);
            if restoring.is_none() {
                self.state(owner, EngineState::Connected { secured }).await;
            }
        }
        self.publish_if_due(false);
        self.ring(false).await;
    }

    pub(super) async fn fail_closed(&mut self, why: E2eeFailure) {
        self.fail_secure(VoiceError::E2ee(why)).await;
    }

    async fn fail_secure(&mut self, error: VoiceError) {
        if let Some(owner) = self.end() {
            self.failed(owner, error, DisconnectReason::ConnectionLost)
                .await;
        }
    }
}
