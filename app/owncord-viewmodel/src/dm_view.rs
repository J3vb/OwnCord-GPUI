//! What the DM popup and the Direct panel remember while the app runs
//! (design UI-12): the size the user gave the popup on each server and the
//! panel tab last chosen. Nothing here is saved to disk.

use std::collections::HashMap;

use owncord_client::types::SessionId;

/// A tab of the Direct panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DirectTab {
    /// The open conversations.
    #[default]
    Chats,
    /// The server's members, each with a "Message" button.
    People,
    /// The waiting message requests, each with its decisions (D-136).
    Requests,
}

/// The remembered DM view state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DmView {
    /// The popup's chosen width and height in whole pixels, per session.
    sizes: HashMap<SessionId, (u32, u32)>,
    tab: DirectTab,
}

impl DmView {
    /// The popup size chosen on `session`, `None` while it has the default.
    pub fn popup_size(&self, session: SessionId) -> Option<(u32, u32)> {
        self.sizes.get(&session).copied()
    }

    /// Remembers the popup size of `session`; `None` goes back to the
    /// default. Returns whether anything changed.
    pub fn set_popup_size(&mut self, session: SessionId, size: Option<(u32, u32)>) -> bool {
        match size {
            Some(s) => self.sizes.insert(session, s) != Some(s),
            None => self.sizes.remove(&session).is_some(),
        }
    }

    /// Forgets `session` (it ended).
    pub fn forget(&mut self, session: SessionId) {
        self.sizes.remove(&session);
    }

    /// The Direct panel's tab.
    pub fn direct_tab(&self) -> DirectTab {
        self.tab
    }

    /// Chooses the Direct panel's tab. Returns whether it changed.
    pub fn set_direct_tab(&mut self, tab: DirectTab) -> bool {
        let changed = self.tab != tab;
        self.tab = tab;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> SessionId {
        SessionId::new(n).unwrap_or_else(|| unreachable!("non-zero test id"))
    }

    #[test]
    fn a_size_is_kept_per_session_and_forgotten_with_it() {
        let mut v = DmView::default();
        assert_eq!(v.popup_size(s(1)), None);
        assert!(v.set_popup_size(s(1), Some((500, 600))));
        assert!(!v.set_popup_size(s(1), Some((500, 600))));
        assert_eq!(
            (v.popup_size(s(1)), v.popup_size(s(2))),
            (Some((500, 600)), None)
        );
        assert!(v.set_popup_size(s(1), None));
        assert!(!v.set_popup_size(s(1), None));
        v.set_popup_size(s(2), Some((400, 480)));
        v.forget(s(2));
        assert_eq!(v.popup_size(s(2)), None);
    }

    #[test]
    fn the_panel_tab_is_remembered() {
        let mut v = DmView::default();
        assert_eq!(v.direct_tab(), DirectTab::Chats);
        assert!(v.set_direct_tab(DirectTab::People));
        assert!(!v.set_direct_tab(DirectTab::People));
        assert_eq!(v.direct_tab(), DirectTab::People);
    }
}
