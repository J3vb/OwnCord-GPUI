//! The message windows of the server on screen.

use gpui::{App, AppContext as _, Entity};
use owncord_client::types::{SessionId, WindowKey};

use super::ViewModels;
use super::apply::Changed;
use crate::conversation::window::MessageWindow;

impl ViewModels {
    /// The window entity for `key` if one exists; never creates one.
    pub fn open_window(&self, key: WindowKey) -> Option<&Entity<MessageWindow>> {
        self.windows.get(&key)
    }

    /// The window entity for `key`, created empty on first use.
    pub fn window(&mut self, key: WindowKey, cx: &mut App) -> Entity<MessageWindow> {
        let tz = self.tz.clone();
        let blocked = self
            .held
            .map_or_else(Vec::new, |s| self.blocks.read(cx).users(s).to_vec());
        self.windows
            .entry(key)
            .or_insert_with(|| {
                cx.new(|_| {
                    let mut w = MessageWindow::new(key, tz);
                    w.set_blocked(&blocked);
                    w
                })
            })
            .clone()
    }

    /// Every open window measures its rows again: something every row
    /// draws by changed outside the deltas (the choice for content from
    /// other sites, UI-21).
    pub fn redraw_windows(&self, cx: &mut App) {
        for w in self.windows.values() {
            w.update(cx, |w, cx| {
                w.redraw_all();
                cx.notify();
            });
        }
    }

    /// Tells the open windows whose messages fold away.
    pub(super) fn fold_blocked(&self, session: SessionId, changed: &mut Changed, cx: &mut App) {
        let users = self.blocks.read(cx).users(session).to_vec();
        for (key, w) in &self.windows {
            if w.update(cx, |w, _| w.set_blocked(&users)) {
                changed.window(*key);
            }
        }
    }
}
