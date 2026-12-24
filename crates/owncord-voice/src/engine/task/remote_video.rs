//! The other people's cameras and screens in the live room: what the views
//! want of them and what the room signals.

use super::{Call, EngineTask, Media};
use crate::room::VideoSignal;

impl EngineTask {
    /// Asks the live room for the cameras and screens the views want, when
    /// that changed.
    pub(super) fn want_video(&mut self) {
        if let Some(Call {
            owner,
            video: own,
            media: Media::Live { room, video, .. },
            ..
        }) = self.call.as_mut()
        {
            self.video.ask(owner.session_id, own.me, video, room);
        }
    }

    pub(super) fn video_signal(&mut self, id: u64, signal: VideoSignal) {
        if let Some(Call {
            owner,
            media: Media::Live {
                id: live, video, ..
            },
            ..
        }) = self.call.as_mut()
            && *live == id
        {
            self.video
                .signal(owner.session_id, video, &mut self.readers, signal);
        }
    }
}
