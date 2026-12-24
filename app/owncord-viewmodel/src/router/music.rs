//! Whose shared music the user hears.

use gpui::App;
use owncord_client::types::UserId;

use super::ViewModels;

impl ViewModels {
    /// Listens to the music of `user` in the held call, or to nobody's.
    pub fn listen(&mut self, user: Option<UserId>, cx: &mut App) {
        let changed = self.call_grid.update(cx, |g, cx| {
            let changed = g.listen(user);
            if changed {
                cx.notify();
            }
            changed
        });
        if changed && self.refresh_voice(cx) {
            self.shown_tree.update(cx, |_, cx| cx.notify());
        }
    }
}
