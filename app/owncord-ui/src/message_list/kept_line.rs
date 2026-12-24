//! The line of a folded run as the reader's place.

use gpui::{ListOffset, px};

use super::items::Items;
use super::{Anchor, MessageList};

impl MessageList {
    /// Keeps the reader at the line that took in the row they had at the top:
    /// that row is folded now, or was the line of a run that an older page
    /// makes longer. The list alone stands below such a line, out of view.
    pub(super) fn keep_line(&self, before: Anchor, old: &Items) {
        if self.items.position(before.key).is_some() {
            return;
        }
        let Some(item_ix) = self.items.containing(before.key) else {
            return;
        };
        let newest = old.position(before.key).and_then(|ix| old.newest_of(ix));
        let was_line = newest.is_some_and(|key| key != before.key);
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: if was_line { before.offset } else { px(0.) },
        });
    }
}
