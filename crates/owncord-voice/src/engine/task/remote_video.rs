//! The other people's cameras and screens in the live room: what the views
//! want of them and what the room signals.

use owncord_voice_api::VideoRules;

use super::{Call, EngineTask, Media};
use crate::room::VideoSignal;

impl Call {
    /// What the server says of video, from now on.
    pub(super) fn set_video_rules(&mut self, rules: VideoRules) {
        let repair = self.video.rules.repair != rules.repair;
        self.video.rules = rules;
        if repair {
            self.repair_video();
        }
    }

    /// Tells the live room whether lost video packets are repaired.
    pub(super) fn repair_video(&self) {
        if let Media::Live { room, .. } = &self.media {
            room.repair_video(self.video.rules.repair);
        }
    }
}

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
