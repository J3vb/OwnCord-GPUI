//! What runs around the action of a menu entry.

use std::rc::Rc;

use gpui::{App, Window};

use super::{EntryKind, MenuHandler, MenuItem};

/// Runs a menu entry's handler in a way of its own ([`MenuItem::through`]).
pub type MenuWrap = Rc<dyn Fn(&MenuHandler, &mut Window, &mut App)>;

impl MenuItem {
    /// Runs `first` before the entry's own action, and before those of the
    /// entries it opens.
    #[must_use]
    pub fn after(self, first: &MenuHandler) -> Self {
        let first = Rc::clone(first);
        let wrap: MenuWrap = Rc::new(move |run, window, cx| {
            first(window, cx);
            run(window, cx);
        });
        self.through(&wrap)
    }

    /// Lets `by` run the entry's own action, and those of the entries it
    /// opens.
    #[must_use]
    pub fn through(mut self, by: &MenuWrap) -> Self {
        self.kind = match self.kind {
            EntryKind::Action(run) => {
                let by = Rc::clone(by);
                EntryKind::Action(Rc::new(move |window, cx| by(&run, window, cx)))
            }
            EntryKind::Submenu(items) => {
                EntryKind::Submenu(items.into_iter().map(|i| i.through(by)).collect())
            }
            kind => kind,
        };
        self
    }
}
