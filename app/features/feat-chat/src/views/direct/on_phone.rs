//! What a phone has of Direct: its button in the top bar, and the rows in
//! the channel list.

use gpui::{AnyElement, App, Context};

use owncord_viewmodel::DirectTab;

use super::DirectDock;
use crate::views::dm_data::DIRECT_ICON_W;

impl DirectDock {
    /// How many wait in Direct (each unread message counts, and each request),
    /// and whether somebody calls.
    pub(super) fn counts(&self, cx: &App) -> (u32, bool) {
        let m = self.models.read(cx);
        let session = m.navigator.read(cx).session();
        let unread = session.map_or(0, |s| m.unread_counts(s, cx).direct);
        let waiting = u32::try_from(self.waiting(cx)).unwrap_or(u32::MAX);
        let calls = m.calls.read(cx);
        let ringing = session
            .and_then(|s| calls.of(s))
            .is_some_and(|c| c.incoming.is_some());
        (unread.saturating_add(waiting), ringing)
    }

    /// The button, as an icon.
    pub(in crate::views) fn in_top_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let (number, ringing) = self.counts(cx);
        self.direct_button((DIRECT_ICON_W, true), number, ringing, cx)
    }

    /// Opens the Direct panel on `tab`.
    pub(in crate::views) fn open_tab(&mut self, tab: DirectTab, cx: &mut Context<Self>) {
        self.nav_update(cx, |n| n.set_direct_tab(tab));
        if !self.models.read(cx).navigator.read(cx).direct_open() {
            self.toggle_direct(cx);
        }
    }

    /// Closes the list of a phone this was picked in.
    pub(in crate::views) fn close_list(&self, cx: &mut Context<Self>) {
        drop(self.shell.update(cx, |shell, cx| {
            if shell.close_lists() {
                cx.notify();
            }
        }));
    }
}
