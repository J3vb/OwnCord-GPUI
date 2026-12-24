//! What whoever draws the list compares, to draw only on a change.

use super::ServerList;

impl ServerList {
    /// What a server lets its users do changed: whoever follows the list
    /// looks at that again.
    pub(crate) fn touch(&mut self) {
        self.touched.bump();
    }

    /// The list with nothing unread: what shows apart from the server tabs.
    pub(crate) fn without_counts(&self) -> Self {
        let mut list = self.clone();
        for e in &mut list.entries {
            (e.unread, e.mentions, e.direct) = (false, 0, 0);
        }
        list
    }
}
