//! What the others in the call send as sound: their tracks, played as they
//! arrive.

use owncord_proto::UserId;

use super::{Call, EngineTask, Media, Track, read_track};
use crate::audio::MediaEvent;
use crate::room::RemoteAudio;

impl EngineTask {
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
        let reader = self.readers.spawn(read_track(pcm, feed));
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
