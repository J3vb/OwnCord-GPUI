//! The sounds this client shares in the call: the sound of a shared screen,
//! and the music of an app. Each is a track of its own.
//!
//! [`EngineTask::share_sounds`] runs after everything the engine does, as
//! [`EngineTask::camera`] does, and brings the captures, their publications
//! and what the client is told in line. Nothing else starts or stops them.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use futures_util::FutureExt;
use owncord_voice_api::{
    SharedSound, SoundShareProblem, SoundShareState, SoundTarget, VoiceError, VoiceOutputKind,
};
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_util::sync::DropGuard;

use super::{Call, Done, EngineTask, MAX_PUBLISH_TRIES, Media, retry_delay};
use crate::app_sound::{AppSounds, CaptureState, SoundCapture, problem};
use crate::room::{LocalSound, PublishFailed};

const BOTH: [SharedSound; 2] = [SharedSound::Stream, SharedSound::Music];

/// Something for each of the two sounds.
#[derive(Default)]
struct Each<T> {
    stream: T,
    music: T,
}

impl<T> Each<T> {
    fn of(&self, sound: SharedSound) -> &T {
        match sound {
            SharedSound::Stream => &self.stream,
            SharedSound::Music => &self.music,
        }
    }

    fn of_mut(&mut self, sound: SharedSound) -> &mut T {
        match sound {
            SharedSound::Stream => &mut self.stream,
            SharedSound::Music => &mut self.music,
        }
    }
}

/// Where captures come from, over calls.
pub(super) struct Sounds {
    from: Arc<dyn AppSounds>,
    changed: Arc<Notify>,
}

impl Sounds {
    pub(super) fn new(from: Arc<dyn AppSounds>) -> Self {
        Self {
            from,
            changed: Arc::default(),
        }
    }

    /// Waits until a capture started or ended.
    pub(super) async fn changed(&self) {
        self.changed.notified().await;
    }
}

/// What the user shares in one call, over its rooms.
#[derive(Default)]
pub(super) struct CallShares(Each<Share>);

struct Share {
    target: Option<SoundTarget>,
    capture: Option<SoundCapture>,
    /// The state last told.
    told: SoundShareState,
}

impl Default for Share {
    fn default() -> Self {
        Self {
            target: None,
            capture: None,
            told: SoundShareState::Off,
        }
    }
}

impl Share {
    /// Captures what is shared now, unless it `waits`. How that goes; `None`
    /// when nothing is shared.
    fn run(&mut self, sounds: &Sounds, waits: bool) -> Option<CaptureState> {
        let Some(target) = self.target.as_ref().filter(|_| !waits) else {
            self.capture = None;
            return None;
        };
        self.capture.take_if(|c| c.target != *target);
        let capture = self.capture.get_or_insert_with(|| {
            SoundCapture::start(&*sounds.from, target.clone(), sounds.changed.clone())
        });
        Some(capture.state())
    }
}

/// The shared sounds in one live room.
#[derive(Default)]
pub(super) struct RoomShares(Each<RoomShare>);

#[derive(Default)]
struct RoomShare {
    publication: Publication,
    /// Publishes that failed in a row.
    tries: u32,
}

#[derive(Default)]
enum Publication {
    #[default]
    None,
    /// Being published; dropping the guard gives it up.
    Publishing {
        /// It was stopped meanwhile: what comes of it is withdrawn, also
        /// when it is shared again by then.
        stale: bool,
        _cancel: DropGuard,
    },
    Live(Box<dyn LocalSound>),
    Withdrawing,
    /// It failed: again at this time.
    Waiting(Instant),
}

impl Call {
    /// When a shared sound is to be published again.
    pub(super) fn share_deadline(&self) -> Option<Instant> {
        let Media::Live { shares, .. } = &self.media else {
            return None;
        };
        let due = BOTH
            .into_iter()
            .filter_map(|sound| match shares.0.of(sound).publication {
                Publication::Waiting(at) => Some(at),
                _ => None,
            });
        due.min()
    }
}

impl EngineTask {
    /// Shares `target` as `sound` in the current call, or nothing.
    pub(super) fn share_sound(&mut self, sound: SharedSound, target: Option<SoundTarget>) {
        if let Some(call) = self.call.as_mut() {
            call.shares.0.of_mut(sound).target = target;
            // The user asks again.
            if let Media::Live { shares, .. } = &mut call.media {
                shares.0.of_mut(sound).tries = 0;
            }
        }
    }

    /// Brings the shared sounds in line with what is wanted of them now.
    pub(super) async fn share_sounds(&mut self) {
        for sound in BOTH {
            let told = self.share_step(sound);
            if let Some(owner) = self.call.as_ref().map(|c| c.owner) {
                for kind in told {
                    self.emit(owner, kind).await;
                }
            }
        }
    }

    fn share_step(&mut self, sound: SharedSound) -> Vec<VoiceOutputKind> {
        let mut out = Vec::new();
        let shows = self.screen.shows();
        let Some(call) = self.call.as_mut() else {
            return out;
        };
        // Only heard with a picture.
        let stream = sound == SharedSound::Stream;
        let (on, waits) = (!stream || call.screen.on(), stream && !shows);
        let share = call.shares.0.of_mut(sound);
        let mut capture = share.run(&self.sounds, waits);
        let failed = match (&capture, &call.media) {
            (None, _) => None,
            _ if !call.sounds_allowed => Some(SoundShareProblem::NotAllowed),
            (Some(CaptureState::Ended(why)), _) => Some(problem(*why)),
            (_, Media::Live { shares, .. }) if shares.0.of(sound).tries >= MAX_PUBLISH_TRIES => {
                Some(SoundShareProblem::NotSent)
            }
            _ => None,
        };
        if let Some(why) = failed {
            tracing::info!(target: "owncord_voice", ?sound, ?why, "a shared sound stopped");
            share.target = None;
            capture = share.run(&self.sounds, waits);
            if let Media::Live { shares, .. } = &mut call.media {
                shares.0.of_mut(sound).tries = 0;
            }
            out.push(VoiceOutputKind::Error(VoiceError::SoundShare(sound, why)));
        }

        let wanted = on && share.target.is_some();
        self.publish_share(sound, wanted, capture);

        if let Some(call) = self.call.as_mut() {
            let live = match &call.media {
                Media::Live { shares, .. } => match &shares.0.of(sound).publication {
                    Publication::Live(track) => Some(track.sink()),
                    _ => None,
                },
                _ => None,
            };
            let share = call.shares.0.of_mut(sound);
            let state = match (&share.target, &live) {
                (None, _) => SoundShareState::Off,
                (Some(_), Some(_)) => SoundShareState::On,
                (Some(_), None) => SoundShareState::Starting,
            };
            if let Some(capture) = &share.capture {
                capture.send_to(live);
            }
            if state != share.told {
                share.told = state;
                out.push(VoiceOutputKind::SoundShare(sound, state));
            }
        }
        out
    }

    /// Publishes the sound in the live room once its capture runs, or
    /// withdraws it when it is not `wanted`. While it waits for another
    /// window's first picture the publication stays, without sound.
    fn publish_share(&mut self, sound: SharedSound, wanted: bool, capture: Option<CaptureState>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let secured = call.secured;
        let Media::Live {
            id,
            room,
            shares,
            restoring,
            ..
        } = &mut call.media
        else {
            return;
        };
        let id = *id;
        let share = shares.0.of_mut(sound);
        match &mut share.publication {
            Publication::Publishing { stale, .. } => *stale |= !wanted,
            Publication::Live(_) if !wanted => return self.withdraw_share(id, sound),
            Publication::Waiting(at) if !wanted || *at <= Instant::now() => {
                share.publication = Publication::None;
            }
            _ => {}
        }
        if capture == Some(CaptureState::Running)
            && secured
            && restoring.is_none()
            && matches!(share.publication, Publication::None)
            && let Some(publish) = room.publish_sound(sound)
        {
            let cancel = self.stop.child_token();
            share.publication = Publication::Publishing {
                stale: false,
                _cancel: cancel.clone().drop_guard(),
            };
            self.work.spawn(async move {
                let result = tokio::select! {
                    r = AssertUnwindSafe(publish).catch_unwind() => r.unwrap_or(Err(PublishFailed)),
                    () = cancel.cancelled() => Err(PublishFailed),
                };
                Done::SharePublished { id, sound, result }
            });
        }
    }

    fn room_share(&mut self, id: u64, sound: SharedSound) -> Option<&mut RoomShare> {
        match self.call.as_mut().map(|c| &mut c.media) {
            Some(Media::Live {
                id: live, shares, ..
            }) if *live == id => Some(shares.0.of_mut(sound)),
            _ => None,
        }
    }

    /// A publish of `sound` in room `id` ended. The send slot is set on the
    /// room again, as for the microphone.
    pub(super) fn share_published(
        &mut self,
        id: u64,
        sound: SharedSound,
        result: Result<Box<dyn LocalSound>, PublishFailed>,
    ) {
        let Some(share) = self.room_share(id, sound) else {
            return;
        };
        let Publication::Publishing { stale, .. } = share.publication else {
            return;
        };
        match result {
            Ok(track) => {
                share.tries = 0;
                share.publication = Publication::Live(track);
                if let Some(Call {
                    send,
                    media: Media::Live { room, .. },
                    ..
                }) = &self.call
                {
                    room.send_with(*send);
                }
                if stale {
                    self.withdraw_share(id, sound);
                }
            }
            Err(PublishFailed) => {
                share.tries += 1;
                let tries = share.tries;
                tracing::info!(target: "owncord_voice", ?sound, tries, "shared sound not published");
                share.publication = Publication::Waiting(Instant::now() + retry_delay(tries));
            }
        }
    }

    /// Ends the publication of `sound` in room `id`; its sound stops here at
    /// once.
    fn withdraw_share(&mut self, id: u64, sound: SharedSound) {
        let Some(share) = self.room_share(id, sound) else {
            return;
        };
        if !matches!(share.publication, Publication::Live(_)) {
            return;
        }
        let was = std::mem::replace(&mut share.publication, Publication::Withdrawing);
        let Publication::Live(track) = was else {
            return;
        };
        if let Some(call) = &self.call
            && let Some(capture) = &call.shares.0.of(sound).capture
        {
            capture.send_to(None);
        }
        self.work.spawn(async move {
            let _ = AssertUnwindSafe(track.withdraw()).catch_unwind().await;
            Done::ShareWithdrawn { id, sound }
        });
    }

    /// The publication is gone: a new one follows when it is wanted.
    pub(super) fn share_withdrawn(&mut self, id: u64, sound: SharedSound) {
        if let Some(share) = self.room_share(id, sound)
            && matches!(share.publication, Publication::Withdrawing)
        {
            share.publication = Publication::None;
        }
    }

    /// Replaces publications the room no longer holds.
    pub(super) fn check_shares(&mut self, id: u64) {
        for sound in BOTH {
            if let Some(share) = self.room_share(id, sound)
                && let Publication::Live(track) = &share.publication
                && !track.is_published()
            {
                self.withdraw_share(id, sound);
            }
        }
    }
}
