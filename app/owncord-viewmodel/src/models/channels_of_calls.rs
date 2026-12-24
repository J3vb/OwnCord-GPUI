//! What the call needs to know of a server's voice channels.

use std::sync::Arc;

use gpui::App;
use owncord_client::types::{ChannelKind, SessionId};

use super::ViewModels;

impl ViewModels {
    /// Keeps `session`'s voice channel names, AFK channels and video limits
    /// for the call.
    pub(super) fn set_channel_names(&mut self, session: SessionId, cx: &mut App) {
        let Some(tree) = self.tree_of(session, cx) else {
            return;
        };
        let channels = || {
            let all = tree.groups().iter().flat_map(|g| g.channels.iter());
            all.filter(|c| c.kind == ChannelKind::Voice)
        };
        let names = channels().map(|c| (c.id, Arc::clone(&c.name))).collect();
        let afk = (channels().filter(|c| c.voice.afk)).map(|c| c.id).collect();
        let limits = (channels().filter(|c| c.voice.max_video > 0))
            .map(|c| (c.id, c.voice.max_video))
            .collect();
        self.voice.update(cx, |v, cx| {
            if v.set_channel_names(session, names)
                | v.set_afk_channels(session, afk)
                | v.set_video_limits(session, limits)
            {
                cx.notify();
            }
        });
    }
}
