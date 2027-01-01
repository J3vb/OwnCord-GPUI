//! The microphone of the live room: its publication, the right to use it
//! and self-mute.

use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures_util::FutureExt;
use owncord_voice_api::{VoiceError, VoiceOutputKind};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{Call, Done, EngineTask, LiveAudio, Media, retry_delay};
use crate::room::{LocalMic, PublishFailed};

/// The microphone of a live room.
#[derive(Default)]
pub(super) enum Mic {
    /// Not published (muted since the join, or no capture path).
    #[default]
    None,
    /// Publishing; `cancel` gives it up.
    Publishing(CancellationToken),
    /// Published; frames flow while unmuted.
    Live(Box<dyn LocalMic>),
    /// Its publication is being ended (the media server withdrew it).
    Withdrawing,
    /// The last `tries` publishes failed. Retried at `retry_at`, or on an
    /// unmute and after a reconnect if that is sooner. `None`: the room has
    /// no way to publish.
    Failed {
        tries: u32,
        retry_at: Option<Instant>,
    },
}

/// Quick tries at a publish, [`retry_delay`] apart. After so many failures in
/// a row the client is told that the microphone is not sent.
pub(crate) const MAX_PUBLISH_TRIES: u32 = 4;

/// Between the tries after those.
const SLOW_RETRY: Duration = Duration::from_secs(30);

impl EngineTask {
    /// Publishes the microphone when the room is live, keyed and secured,
    /// the media server takes a microphone from this user, it is not muted,
    /// and a capture path exists. After a failure it waits for its retry time
    /// unless `now` (an unmute, a restored connection), and while the SDK
    /// restores the connection it waits for that. The publish runs in the task
    /// set; its result comes back as `Done::Published`.
    pub(super) fn publish_if_due(&mut self, now: bool) {
        if !self.audio.captures() {
            return;
        }
        let Some(call) = self.call.as_mut() else {
            return;
        };
        if !call.secured || call.mic_muted() || call.listen_only {
            return;
        }
        let Media::Live {
            id,
            room,
            audio,
            restoring: None,
            ..
        } = &mut call.media
        else {
            return;
        };
        let due = match audio.mic {
            Mic::None => true,
            Mic::Failed { retry_at, .. } => now || retry_at.is_some_and(|at| at <= Instant::now()),
            Mic::Publishing(_) | Mic::Live(_) | Mic::Withdrawing => false,
        };
        if !due {
            return;
        }
        let tries = match audio.mic {
            Mic::Failed { tries, .. } => tries,
            // In a new room the run of failures goes on, with quick tries.
            _ => call.publish_tries.min(1),
        };
        let Some(publish) = room.publish_microphone(call.mic_bitrate) else {
            // No publish path in this room: no timed retry either.
            if let Mic::Failed { retry_at, .. } = &mut audio.mic {
                *retry_at = None;
            }
            return;
        };
        let id = *id;
        let cancel = self.stop.child_token();
        audio.mic = Mic::Publishing(cancel.clone());
        audio.revoked = false;
        call.publish_tries = tries;
        self.work.spawn(async move {
            let result = tokio::select! {
                r = AssertUnwindSafe(publish).catch_unwind() => r.unwrap_or(Err(PublishFailed)),
                () = cancel.cancelled() => Err(PublishFailed),
            };
            Done::Published { id, result }
        });
    }

    /// A microphone publish ended. The send slot is set on the room again
    /// (the new track's sender included) before the capture is attached, so
    /// no frame goes out under another slot's key (E2E-5).
    pub(super) async fn published(
        &mut self,
        id: u64,
        result: Result<Box<dyn LocalMic>, PublishFailed>,
    ) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let muted = call.mic_muted();
        let send = call.send;
        let listen_only = call.listen_only;
        let Media::Live {
            id: live,
            room,
            audio,
            ..
        } = &mut call.media
        else {
            return;
        };
        if *live != id || !matches!(audio.mic, Mic::Publishing(_)) {
            return;
        }
        match result {
            // The right to speak went away meanwhile, and the media server
            // dropped the publication with it.
            Ok(mic) if listen_only || audio.revoked => {
                audio.mic = Mic::Live(mic);
                self.withdraw(id);
            }
            Err(PublishFailed) if listen_only => audio.mic = Mic::None,
            Ok(mic) => {
                room.send_with(send);
                mic.set_muted(muted);
                self.audio.attach_microphone(Some(mic.sink()));
                audio.mic = Mic::Live(mic);
                call.publish_tries = 0;
                self.mic_not_sent(false).await;
            }
            Err(PublishFailed) => {
                let tries = call.publish_tries.saturating_add(1);
                call.publish_tries = tries;
                let quick = tries < MAX_PUBLISH_TRIES;
                let wait = if quick {
                    retry_delay(tries)
                } else {
                    SLOW_RETRY
                };
                tracing::info!(target: "owncord_voice", tries, "microphone not published");
                audio.mic = Mic::Failed {
                    tries,
                    retry_at: Some(Instant::now() + wait),
                };
                // Told once per run of failures, and only who wants to be
                // heard.
                if muted {
                    return;
                }
                if tries == 1 && !call.mic_not_sent {
                    let owner = call.owner;
                    self.emit(owner, VoiceOutputKind::Error(VoiceError::Microphone))
                        .await;
                }
                if !quick {
                    self.mic_not_sent(true).await;
                }
            }
        }
    }

    /// Tells the client whether the microphone cannot be sent for now.
    async fn mic_not_sent(&mut self, not_sent: bool) {
        if let Some(call) = self.call.as_mut()
            && call.mic_not_sent != not_sent
        {
            call.mic_not_sent = not_sent;
            let owner = call.owner;
            self.emit(owner, VoiceOutputKind::MicrophoneNotSent(not_sent))
                .await;
        }
    }

    /// The failures so far no longer count: the next one is told again.
    async fn forget_mic_tries(&mut self) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        call.publish_tries = 0;
        if let Media::Live { audio, .. } = &mut call.media
            && let Mic::Failed { tries, .. } = &mut audio.mic
        {
            *tries = 0;
        }
        self.mic_not_sent(false).await;
    }

    /// Ends the publication of room `id`'s live microphone; captured frames
    /// stop here at once. [`Self::withdrawn`] comes after it.
    fn withdraw(&mut self, id: u64) {
        let Some(Call {
            media: Media::Live {
                id: live, audio, ..
            },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if *live != id || !matches!(audio.mic, Mic::Live(_)) {
            return;
        }
        let Mic::Live(mic) = std::mem::replace(&mut audio.mic, Mic::Withdrawing) else {
            return;
        };
        self.audio.attach_microphone(None);
        self.work.spawn(async move {
            let _ = AssertUnwindSafe(mic.withdraw()).catch_unwind().await;
            Done::Withdrawn { id }
        });
    }

    /// The publication is gone: a new one follows when one is due.
    pub(super) fn withdrawn(&mut self, id: u64) {
        if let Some(Call {
            media: Media::Live {
                id: live, audio, ..
            },
            ..
        }) = self.call.as_mut()
            && *live == id
            && matches!(audio.mic, Mic::Withdrawing)
        {
            audio.mic = Mic::None;
            self.publish_if_due(false);
        }
    }

    /// The media server takes a microphone from this user, or no longer.
    /// Taking the right away also ends the publication there, and giving it
    /// back does not bring it back (the current client's `session.rs`), so
    /// it ends here too and a new one follows.
    pub(super) async fn mic_permission(&mut self, id: u64, allowed: bool) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        if call.listen_only != allowed {
            return;
        }
        call.listen_only = !allowed;
        if let Media::Live { audio, .. } = &mut call.media {
            audio.revoked |= !allowed && matches!(audio.mic, Mic::Publishing(_));
        }
        let owner = call.owner;
        self.emit(owner, VoiceOutputKind::ListenOnly(!allowed))
            .await;
        self.forget_mic_tries().await;
        if allowed {
            self.publish_if_due(true);
        } else {
            self.withdraw(id);
        }
        self.ring(false).await;
    }

    /// Replaces a live microphone the room no longer holds.
    pub(super) fn check_microphone(&mut self, id: u64) {
        if let Some(Call {
            media: Media::Live { audio, .. },
            ..
        }) = &self.call
            && let Mic::Live(mic) = &audio.mic
            && !mic.is_published()
        {
            self.withdraw(id);
        }
    }

    /// Applies the call's mute (self-mute or deafen) to the capture and the
    /// track, publishes on an unmute, and reports the ring.
    pub(super) async fn apply_mute(&mut self) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let muted = call.mic_muted();
        self.audio.set_muted(muted);
        if let Media::Live {
            audio: LiveAudio {
                mic: Mic::Live(mic),
                ..
            },
            stats,
            ..
        } = &mut call.media
        {
            mic.set_muted(muted);
            if muted {
                stats.meter.paused();
            }
        }
        self.forget_mic_tries().await;
        if !muted {
            self.publish_if_due(true);
        }
        self.ring(false).await;
    }
}
