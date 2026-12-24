//! Somebody's video on the stage, after a click on them.

use gpui::App;
use owncord_client::types::{UserId, VideoKind, VideoSource};

use super::ViewModels;

impl ViewModels {
    /// Shows whom the user clicked on before they joined, if they still show
    /// video.
    pub(super) fn show_next(&self, cx: &mut App) {
        let next = self.voice.update(cx, |v, _| v.take_watch_next());
        if let Some(user) = next
            && self.call_grid.read(cx).videos().any(|v| v.user == user)
        {
            self.show_person(user, cx);
        }
    }

    /// Opens the call with the screen of `user`, else their camera, on the
    /// stage; one that plays in a window of its own comes to the front there.
    pub fn show_person(&self, user: UserId, cx: &mut App) {
        self.open_call(cx);
        self.call_grid.update(cx, |g, cx| {
            let of = |kind| VideoSource { user, kind };
            let shown = [VideoKind::Screen, VideoKind::Camera]
                .map(of)
                .into_iter()
                .find(|v| g.videos().any(|s| s == *v));
            if let Some(source) = shown {
                g.play(source, true);
                if g.popped(source) {
                    g.raise(Some(source));
                } else {
                    g.set_stage(Some(source));
                }
                cx.notify();
            }
        });
    }
}
