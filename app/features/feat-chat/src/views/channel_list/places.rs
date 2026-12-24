//! Where the reader is in the channel list of each server.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use gpui::{ListOffset, ListState};
use owncord_client::types::SessionId;

#[derive(Default)]
pub(super) struct Places {
    /// The server whose rows are in the list.
    shown: Cell<Option<SessionId>>,
    /// Where the list goes when that server's rows come.
    wanted: Cell<Option<ListOffset>>,
    /// Where the reader left the others.
    left: RefCell<HashMap<SessionId, ListOffset>>,
}

impl Places {
    /// The rows of `session` come into `list`. Only the servers that are
    /// `there` keep their place.
    pub(super) fn show(
        &self,
        session: Option<SessionId>,
        list: &ListState,
        there: impl Fn(SessionId) -> bool,
    ) {
        if self.shown.get() == session {
            return;
        }
        let mut left = self.left.borrow_mut();
        let place = self.wanted.take();
        let place = place.unwrap_or_else(|| list.logical_scroll_top());
        if let Some(before) = self.shown.replace(session) {
            left.insert(before, place);
        }
        left.retain(|session, _| there(*session));
        let place = session.and_then(|s| left.remove(&s));
        self.wanted.set(Some(place.unwrap_or_default()));
    }

    /// Goes there, now that the rows are in `list`.
    pub(super) fn go(&self, list: &ListState) {
        if list.item_count() > 0
            && let Some(place) = self.wanted.take()
        {
            list.scroll_to(place);
        }
    }
}
