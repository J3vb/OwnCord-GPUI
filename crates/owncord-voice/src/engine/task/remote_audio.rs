//! The other people's tracks: each one played into its own ring, and what
//! the audio side and the frame cryptors report about them.

use std::collections::HashMap;
use std::sync::Arc;

use futures_util::StreamExt;
use owncord_proto::UserId;
use owncord_voice_api::VoiceOutputKind;
use tokio::task::AbortHandle;

use super::super::unheard::{Heard, Unheard};
use super::{Call, EngineTask, Media, Mic};
use crate::audio::{AudioEvent, AudioIo, MediaEvent, PeerFeed, PeerKey, Sound};
use crate::room::{PcmStream, RemoteAudio};

/// One remote track being played: its playout ring and its reader task.
pub(super) struct Track {
    user: UserId,
    sound: Sound,
    pub(super) key: PeerKey,
    pub(super) reader: AbortHandle,
}

/// The audio of a live room: the microphone and the remote tracks.
#[derive(Default)]
pub(super) struct LiveAudio {
    pub(super) mic: Mic,
    /// The right to speak was taken away while the microphone was being
    /// published: what comes of it is withdrawn, also when the right is
    /// back by then.
    pub(super) revoked: bool,
    pub(super) tracks: HashMap<Arc<str>, Track>,
    pub(super) unheard: Box<Unheard>,
}

impl LiveAudio {
    /// Stops everything this room's audio feeds: a publish in flight, the
    /// capture into its track, every track reader and playout ring.
    pub(super) fn release(self, audio: &dyn AudioIo) {
        match self.mic {
            Mic::Publishing(cancel) => cancel.cancel(),
            Mic::Live(_) => audio.attach_microphone(None),
            Mic::None | Mic::Withdrawing | Mic::Failed { .. } => {}
        }
        for track in self.tracks.into_values() {
            track.reader.abort();
            audio.remove_peer(track.key);
        }
    }
}

/// Copies one remote track's decoded audio into its playout ring.
pub(super) async fn read_track(mut pcm: PcmStream, mut feed: PeerFeed, heard: Heard) {
    while let Some(samples) = pcm.next().await {
        heard.note(&samples);
        // A full ring (nothing playing) drops what does not fit.
        feed.push(&samples);
    }
}

impl EngineTask {
    pub(super) async fn audio_event(&mut self, event: AudioEvent) {
        match event {
            AudioEvent::Ring(verdict) => {
                if let Some(call) = self.call.as_mut() {
                    call.verdict = verdict;
                    self.ring(false).await;
                }
            }
            AudioEvent::Device { call, report } => {
                // A report of an earlier call may still be queued.
                if call == self.calls
                    && let Some(call) = self.call.as_mut()
                    && call.device_news(report)
                {
                    let owner = call.owner;
                    self.emit(owner, VoiceOutputKind::Device(report)).await;
                }
            }
        }
    }

    /// A remote microphone or shared sound of room `id` to play: its reader
    /// copies the decoded audio into a playout ring of its own. A user has
    /// one of each sound; the newest replaces an older one.
    pub(super) fn remote_audio(&mut self, id: u64, track: RemoteAudio) {
        let Some(Call {
            media: Media::Live {
                id: live, audio, ..
            },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if *live != id {
            return;
        }
        let RemoteAudio {
            sid,
            user,
            sound,
            pcm,
        } = track;
        audio.tracks.retain(|old_sid, old| {
            let replaced = *old_sid == sid || (old.user == user && old.sound == sound);
            if replaced {
                old.reader.abort();
                self.audio.remove_peer(old.key);
            }
            !replaced
        });
        let Some(feed) = self.audio.add_peer(Some(user), sound) else {
            return;
        };
        let key = feed.key();
        self.audio.media_event(MediaEvent::TrackPlayed {
            user: Some(user),
            sound,
        });
        let heard = audio.unheard.person(user);
        let reader = self.readers.spawn(read_track(pcm, feed, heard));
        audio.tracks.insert(
            sid,
            Track {
                user,
                sound,
                key,
                reader,
            },
        );
    }

    /// A remote microphone track that is not encrypted with the call's
    /// scheme: never played (the room already unsubscribed it). Logged once
    /// per track, without the participant (E2E-5).
    pub(super) fn remote_audio_refused(&mut self, id: u64, user: Option<UserId>) {
        if !self.is_live_room(id) {
            return;
        }
        tracing::warn!("a remote sound is not end-to-end encrypted: not played");
        self.audio.media_event(MediaEvent::TrackRefused { user });
    }

    /// A frame cryptor state of a participant: logged when it failed.
    pub(super) fn e2ee_state(
        &mut self,
        id: u64,
        user: Option<UserId>,
        ok: bool,
        state: &'static str,
    ) {
        if !self.is_live_room(id) {
            return;
        }
        if !ok {
            tracing::warn!(state, "a frame cryptor reports a failure");
        }
        self.audio
            .media_event(MediaEvent::E2eeState { user, ok, state });
    }

    pub(super) fn remote_audio_ended(&mut self, id: u64, sid: &str) {
        let Some(Call {
            media: Media::Live {
                id: live, audio, ..
            },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if *live != id {
            return;
        }
        if let Some(track) = audio.tracks.remove(sid) {
            track.reader.abort();
            self.audio.remove_peer(track.key);
        }
    }
}
