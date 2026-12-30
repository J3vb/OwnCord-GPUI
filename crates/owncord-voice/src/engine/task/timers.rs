//! What the engine wakes for: the next instant anything is due, and what is
//! done then.

use tokio::time::Instant;

use super::{EngineTask, LiveAudio, Media, Mic};
use crate::e2ee::Input;

impl EngineTask {
    pub(super) fn deadline(&self) -> Option<Instant> {
        let call = self.call.as_ref()?;
        let machine = call.machine.next_deadline().map(Instant::from_std);
        let backoff = match call.media {
            Media::Backoff(due) => Some(due),
            _ => None,
        };
        // A retry counts only while it can run: a muted microphone or an
        // unsecured call waits for the unmute (which publishes at once), and a
        // connection that is being restored for its return, so a retry time
        // already passed must not wake the task again.
        let can_publish =
            call.secured && !call.mic_muted() && !call.listen_only && self.audio.captures();
        let publish = match &call.media {
            _ if !can_publish => None,
            Media::Live {
                audio:
                    LiveAudio {
                        mic: Mic::Failed { retry_at, .. },
                        ..
                    },
                restoring: None,
                ..
            } => *retry_at,
            _ => None,
        };
        let live = match &call.media {
            Media::Live {
                stats,
                restoring,
                video,
                audio,
                ..
            } => [
                stats.due,
                audio.unheard.deadline(),
                call.speakers.deadline(),
                *restoring,
                video.deadline(),
            ],
            _ => [None; 5],
        };
        machine
            .into_iter()
            .chain(backoff)
            .chain(call.ring.deadline())
            .chain(publish)
            .chain(call.own_video_deadline())
            .chain(call.camera_deadline())
            .chain(call.screen_deadline())
            .chain(self.screen_look())
            .chain(call.share_deadline())
            .chain(self.infos.deadline())
            .chain(live.into_iter().flatten())
            .min()
    }

    pub(super) async fn tick(&mut self) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let at = Instant::now();
        if let Media::Backoff(due) = call.media
            && due <= at
        {
            call.media = Media::Idle;
            self.join_if_due();
        } else if let Media::Live {
            restoring: Some(due),
            ..
        } = call.media
            && due <= at
        {
            tracing::info!(target: "owncord_voice", "media connection not restored: joining again");
            self.room_lost().await;
        }
        let machine_due = self
            .call
            .as_ref()
            .and_then(|c| c.machine.next_deadline())
            .is_some_and(|due| Instant::from_std(due) <= at);
        if machine_due {
            self.feed(Input::Tick).await;
        }
        let ring_due = self
            .call
            .as_ref()
            .and_then(|c| c.ring.deadline())
            .is_some_and(|due| due <= at);
        if ring_due {
            self.ring(true).await;
        }
        self.speaking().await;
        self.look_for_unheard().await;
        self.count_if_due();
        self.publish_if_due(false);
        self.want_video();
    }
}
