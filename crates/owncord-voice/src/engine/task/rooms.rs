//! The rooms of a call: when one is joined, what a join or a close brings,
//! the signals of the live room, and rejoining one that was lost.

use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures_util::FutureExt;
use owncord_crypto::KeySlot;
use owncord_voice_api::{
    DisconnectReason, E2eeFailure, EngineState, ShareRights, VoiceError, VoiceOutputKind,
    VoiceOwner,
};
use tokio::time::Instant;

use super::call::{Place, place};
use super::{Done, EngineTask, Live, LiveAudio, LiveRoom, LiveStats, Media, now, retry_delay};
use crate::e2ee::Input;
use crate::room::{JoinFailed, Joined, Rights, RoomRequest, RoomSignal};

/// Joins of a call that may fail in a row before it ends, when no room was
/// joined yet.
pub(crate) const MAX_JOIN_TRIES: u32 = 4;

/// How long a room must stay up before a loss starts a fresh rejoin budget.
pub(crate) const STABLE_AFTER: Duration = Duration::from_secs(30);

/// How long after its room was lost a call is joined again, before it ends.
/// Long enough for a restart of the media server or a longer network drop,
/// and a bound on how long the others see a user who is not there (the
/// current client's `livekitReconnect.ts`).
pub(crate) const REJOIN_FOR: Duration = Duration::from_secs(5 * 60);

/// Rejoins at a short distance before the slow ones.
const FAST_REJOINS: u32 = 5;

/// Wait before the n-th rejoin in a row (n from 1): 3 s, 6 s up to the
/// fifth, then 15 s. Each a little longer (`RoomConnector::spread`).
pub(crate) fn rejoin_delay(n: u32) -> Duration {
    Duration::from_secs(match n {
        0 | 1 => 3,
        2..=FAST_REJOINS => 6,
        _ => 15,
    })
}

/// How long the SDK may restore a room's connection before the engine gives
/// that room up and joins a new one (the current client's
/// `roomEventHandlers.ts`).
pub(crate) const RESTORE_WAIT: Duration = Duration::from_secs(10);

impl EngineTask {
    /// Starts a join when the call is secured, has no room, and every older
    /// room of its channel is closed. Media never flows before the room key is
    /// in place (fail closed).
    pub(super) fn join_if_due(&mut self) {
        if self.stop.is_cancelled() {
            return;
        }
        let ready = self.connector.clients_ready();
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let place = place(&call.owner);
        if !call.secured || !matches!(call.media, Media::Idle) || self.closing.contains(&place) {
            return;
        }
        let keys = call.slot_keys();
        if keys.is_empty() {
            return;
        }
        self.next_room += 1;
        let id = self.next_room;
        let cancel = self.stop.child_token();
        call.media = Media::Joining {
            id,
            cancel: cancel.clone(),
        };
        if !ready {
            // Signalling clients missing: the join fails like a refused one.
            self.work.spawn(async move {
                Done::Joined {
                    id,
                    place,
                    result: Err(JoinFailed),
                }
            });
            return;
        }
        let join = self.connector.connect(
            RoomRequest {
                url: call.url.clone(),
                token: call.token.clone(),
                keys,
                send: call.send,
                rejoin: call.was_live,
            },
            cancel,
            self.stop.clone(),
        );
        self.work.spawn(async move {
            let result = AssertUnwindSafe(join)
                .catch_unwind()
                .await
                .unwrap_or(Err(JoinFailed))
                .map(|joined: Joined| Live {
                    room: LiveRoom(Some(joined.room)),
                    events: joined.events,
                    rights: joined.rights,
                });
            Done::Joined { id, place, result }
        });
    }

    pub(super) fn close_room(&mut self, place: Place, room: LiveRoom) {
        if !room.is_open() {
            return;
        }
        self.closing.push(place);
        self.work.spawn(async move {
            let _ = AssertUnwindSafe(room.close()).catch_unwind().await;
            Done::Closed(place)
        });
    }

    /// One room fewer is closing in `place`.
    fn closed(&mut self, place: Place) {
        if let Some(at) = self.closing.iter().position(|p| *p == place) {
            self.closing.swap_remove(at);
        }
    }

    /// Ends the current call: its keys are wiped and its room is closed in the
    /// background. Returns the call's owner.
    pub(super) fn end(&mut self) -> Option<VoiceOwner> {
        let mut call = self.call.take()?;
        let place = place(&call.owner);
        // The room comes first: whatever else fails here, the next call of
        // this channel waits until it is gone, and nobody is heard or seen.
        match std::mem::replace(&mut call.media, Media::Idle) {
            Media::Live {
                room, audio, video, ..
            } => {
                self.close_room(place, room);
                audio.release(&*self.audio);
                self.video.release(*video);
            }
            Media::Joining { cancel, .. } => {
                // Counted until the join returns; cancelled, it returns at
                // once (after the room it may have made is closed).
                self.closing.push(place);
                cancel.cancel();
            }
            Media::Idle | Media::Backoff(_) => {}
        }
        drop(call.machine.handle(now(), Input::Ended));
        call.keys = [None, None];
        // At once, not when the room is closed.
        self.camera.stop_sending();
        self.screen.stop();
        self.audio.end_call();
        Some(call.owner)
    }

    pub(super) async fn done(&mut self, done: Done) {
        match done {
            Done::Closed(place) => {
                self.closed(place);
                self.join_if_due();
            }
            Done::Published { id, result } => self.published(id, result).await,
            Done::Withdrawn { id } => self.withdrawn(id),
            Done::VideoPublished { id, which, result } => self.video_published(id, which, result),
            Done::VideoWithdrawn { id, which } => self.video_withdrawn(id, which),
            Done::SharePublished { id, sound, result } => self.share_published(id, sound, result),
            Done::ShareWithdrawn { id, sound } => self.share_withdrawn(id, sound),
            Done::Counted {
                id,
                counters,
                camera,
            } => self.counted(id, counters, camera).await,
            Done::StreamRead {
                id,
                source,
                counters,
            } => self.stream_read(id, source, counters),
            Done::Joined { id, place, result } => {
                // It runs no more: a call that ends now waits for no join.
                let current = self
                    .call
                    .as_mut()
                    .filter(|c| matches!(c.media, Media::Joining { id: j, .. } if j == id))
                    .map(|c| c.media = Media::Idle)
                    .is_some();
                if !current {
                    // A join of an ended call: close what it made.
                    self.closed(place);
                    match result {
                        Ok(live) => self.close_room(place, live.room),
                        Err(JoinFailed) => self.join_if_due(),
                    }
                    return;
                }
                match result {
                    Ok(live) => self.joined(id, live).await,
                    Err(JoinFailed) => self.join_failed().await,
                }
            }
        }
    }

    async fn joined(&mut self, id: u64, live: Live) {
        let Live {
            room,
            events,
            rights,
        } = live;
        let Some(call) = self.call.as_mut() else {
            return;
        };
        // Keys may have changed while the join ran: put the current ones in.
        let mut keyed = true;
        for (slot, key) in [KeySlot::Zero, KeySlot::One].into_iter().zip(&call.keys) {
            if let Some(key) = key {
                keyed &= room.set_key(slot, key.expose());
            }
        }
        room.send_with(call.send);
        if !call.secured {
            room.hold(true);
        }
        call.media = Media::Live {
            id,
            room,
            events,
            since: Instant::now(),
            audio: LiveAudio::default(),
            own: Box::default(),
            shares: Box::default(),
            video: Box::default(),
            stats: Box::new(LiveStats::new(self.audio.mic_opens(), &self.stop)),
            restoring: None,
        };
        // A new room repairs no video and receives no sounds by itself.
        if call.video.rules.repair {
            call.repair_video();
        }
        if call.sounds.any() {
            call.want_sounds();
        }
        call.speakers.reset();
        call.was_live = true;
        let owner = call.owner;
        let secured = call.secured;
        if keyed {
            self.state(owner, EngineState::Connected { secured }).await;
            self.rights(id, rights).await;
            self.publish_if_due(false);
            self.want_video();
        } else {
            self.fail_closed(E2eeFailure::NoRoomKey).await;
        }
    }

    /// What the media server takes from this user, at the join and when it
    /// changes. The camera, the screen and the shared sounds follow by
    /// themselves.
    async fn rights(&mut self, id: u64, rights: Rights) {
        if self.is_live_room(id)
            && let Some(call) = self.call.as_mut()
        {
            let now = ShareRights {
                camera: rights.camera,
                screen: rights.screen,
                sound: rights.shared_sound,
            };
            let changed = std::mem::replace(&mut call.rights, now) != now;
            let owner = call.owner;
            if changed {
                self.emit(owner, VoiceOutputKind::ShareRights(now)).await;
            }
            self.mic_permission(id, rights.microphone).await;
        }
    }

    /// Whether room `id` is the live room of the held call.
    pub(super) fn is_live_room(&self, id: u64) -> bool {
        matches!(
            self.call.as_ref().map(|c| &c.media),
            Some(Media::Live { id: live, .. }) if *live == id
        )
    }

    /// A join failed, or a joined room was lost: try again after a delay
    /// (section 9.2, held calls only). A call that had a room goes on for
    /// [`REJOIN_FOR`] after it lost it, one that never had one for
    /// [`MAX_JOIN_TRIES`] joins.
    async fn join_failed(&mut self) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        call.failures += 1;
        let at = Instant::now();
        let (retry_at, over) = if call.was_live {
            let lost_at = *call.lost_at.get_or_insert(at);
            let wait = rejoin_delay(call.failures);
            let retry_at = at + wait + self.connector.spread(wait);
            (retry_at, retry_at > lost_at + REJOIN_FOR)
        } else {
            let over = call.failures >= MAX_JOIN_TRIES;
            (at + retry_delay(call.failures), over)
        };
        if over {
            if let Some(owner) = self.end() {
                self.failed(owner, VoiceError::Connect, DisconnectReason::ConnectionLost)
                    .await;
            }
            return;
        }
        call.media = Media::Backoff(retry_at);
        if call.was_live {
            let owner = call.owner;
            self.state(owner, EngineState::Reconnecting).await;
        }
    }

    pub(super) async fn room_signal(&mut self, signal: (u64, Option<RoomSignal>)) {
        let (id, signal) = signal;
        let signal = match signal {
            Some(RoomSignal::RemoteAudio(track)) => return self.remote_audio(id, track),
            Some(RoomSignal::RemoteAudioEnded { sid }) => {
                return self.remote_audio_ended(id, &sid);
            }
            Some(RoomSignal::RemoteAudioRefused { user }) => {
                return self.remote_audio_refused(id, user);
            }
            Some(RoomSignal::SharedSounds(shared)) => return self.sounds_shared(id, shared).await,
            Some(RoomSignal::Video(signal)) => return self.video_signal(id, signal),
            Some(RoomSignal::E2ee { user, ok, state }) => {
                return self.e2ee_state(id, user, ok, state);
            }
            Some(RoomSignal::Speakers(users)) => {
                if self.is_live_room(id)
                    && let Some(call) = self.call.as_mut()
                {
                    call.speakers.detected(&users, Instant::now());
                    self.speaking().await;
                    self.look_for_unheard().await;
                }
                return;
            }
            Some(RoomSignal::Rights(rights)) => return self.rights(id, rights).await,
            other => other,
        };
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let secured = call.secured;
        let owner = call.owner;
        let Media::Live {
            id: live,
            restoring,
            audio,
            ..
        } = &mut call.media
        else {
            return;
        };
        if *live != id {
            return;
        }
        match signal {
            Some(RoomSignal::Reconnecting) => {
                restoring.get_or_insert(Instant::now() + RESTORE_WAIT);
                audio.unheard.reset();
                call.speakers.reset();
                self.state(owner, EngineState::Reconnecting).await;
            }
            Some(RoomSignal::Reconnected) => {
                *restoring = None;
                call.speakers.reset();
                self.state(owner, EngineState::Connected { secured }).await;
                self.speaking().await;
                self.check_microphone(id);
                self.publish_if_due(true);
                self.restore_videos(id);
                self.check_videos(id);
                self.check_shares(id);
            }
            Some(RoomSignal::Withdrawn) => {
                self.check_microphone(id);
                self.check_videos(id);
                self.check_shares(id);
            }
            Some(RoomSignal::Lost) | None => self.room_lost().await,
            Some(
                RoomSignal::Rights(_)
                | RoomSignal::RemoteAudio(_)
                | RoomSignal::RemoteAudioEnded { .. }
                | RoomSignal::RemoteAudioRefused { .. }
                | RoomSignal::SharedSounds(_)
                | RoomSignal::Video(_)
                | RoomSignal::Speakers(_)
                | RoomSignal::E2ee { .. },
            ) => {}
        }
    }

    /// The live room is gone, or given up: its audio ends, it is closed,
    /// and the call is joined again.
    pub(super) async fn room_lost(&mut self) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        if let Media::Live {
            room,
            since,
            audio,
            video,
            ..
        } = std::mem::replace(&mut call.media, Media::Idle)
        {
            if since.elapsed() >= STABLE_AFTER {
                call.failures = 0;
                call.lost_at = None;
            }
            let place = place(&call.owner);
            audio.release(&*self.audio);
            self.video.release(*video);
            self.close_room(place, room);
        }
        self.tell_sounds(Vec::new()).await;
        self.join_failed().await;
    }
}
