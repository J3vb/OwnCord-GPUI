//! The open DM tabs of one session (design UI-12): a new one goes in front,
//! and a drag along the row puts a tab anywhere. They follow the rules of the current client's `dmTabs/openTabs.ts` (J3vb/OwnCord):
//! picking a conversation gives it a tab, x closes it, picking a tab that
//! did not fit puts it in front, a new message in a conversation
//! without a tab brings the tab back, and a conversation that leaves the
//! DM list loses its tab.

use std::collections::HashMap;

use owncord_client::types::ChannelId;

/// More tabs than this are dropped from the end of the row.
const MAX_OPEN_TABS: usize = 20;

/// `ids` with `id` in the place of `target` and the rest closed up around it;
/// `None` when that changes nothing.
pub fn moved_to(ids: &[ChannelId], id: ChannelId, target: ChannelId) -> Option<Vec<ChannelId>> {
    let place = |c| ids.iter().position(|i| *i == c);
    let (from, to) = (place(id)?, place(target)?);
    let mut next = ids.to_vec();
    next.remove(from);
    next.insert(to, id);
    (from != to).then_some(next)
}

/// One session's open tabs and the DM list they were last checked against.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DmTabs {
    ids: Vec<ChannelId>,
    /// The saved tabs were taken over: from now on these are the ones to
    /// save.
    restored: bool,
    /// Each listed DM's unread plus mentions at the last check; `None`
    /// until the first list arrives.
    baseline: Option<HashMap<ChannelId, u32>>,
}

impl DmTabs {
    /// The open tabs, in the order of the row.
    pub fn ids(&self) -> &[ChannelId] {
        &self.ids
    }

    /// Whether `channel` has a tab.
    pub fn contains(&self, channel: ChannelId) -> bool {
        self.ids.contains(&channel)
    }

    /// Gives `channel` a tab; a tab already open keeps its place. Returns
    /// whether anything changed.
    pub fn open(&mut self, channel: ChannelId) -> bool {
        if self.contains(channel) {
            return false;
        }
        self.ids.insert(0, channel);
        self.ids.truncate(MAX_OPEN_TABS);
        true
    }

    /// Puts `channel`'s tab in front, opening it when it has none.
    pub fn promote(&mut self, channel: ChannelId) -> bool {
        if self.ids.first() == Some(&channel) {
            return false;
        }
        self.ids.retain(|c| *c != channel);
        self.ids.insert(0, channel);
        self.ids.truncate(MAX_OPEN_TABS);
        true
    }

    /// Moves `channel`'s tab to the place `slot`. Returns whether anything
    /// changed.
    pub fn move_to(&mut self, channel: ChannelId, slot: usize) -> bool {
        let target = self.ids.get(slot).copied();
        let next = target.and_then(|t| moved_to(&self.ids, channel, t));
        let moved = next.is_some();
        self.ids = next.unwrap_or_else(|| std::mem::take(&mut self.ids));
        moved
    }

    /// Takes over the tabs saved at the last run, behind the ones opened
    /// since. Those whose DM is gone close, now or with the first list.
    /// Returns whether anything changed.
    pub fn restore(&mut self, saved: &[ChannelId]) -> bool {
        self.restored = true;
        let before = self.ids.len();
        for id in saved {
            if !self.contains(*id) && self.listed(*id) {
                self.ids.push(*id);
            }
        }
        self.ids.truncate(MAX_OPEN_TABS);
        self.ids.len() != before
    }

    /// Whether the saved tabs were taken over.
    pub fn restored(&self) -> bool {
        self.restored
    }

    /// Whether `channel` may be an open DM: no list says otherwise.
    fn listed(&self, channel: ChannelId) -> bool {
        self.baseline
            .as_ref()
            .is_none_or(|list| list.is_empty() || list.contains_key(&channel))
    }

    /// Closes the tabs of `channels`; ids without a tab are ignored.
    pub fn close(&mut self, channels: &[ChannelId]) -> bool {
        let before = self.ids.len();
        self.ids.retain(|c| !channels.contains(c));
        self.ids.len() != before
    }

    /// Checks the DM list (each DM with its unread plus mentions): a DM
    /// without a tab whose count rose gets one, and a tab whose DM left the
    /// list closes. The first list only sets the baseline, so what the
    /// server reports at sign-in opens nothing, and closes the saved tabs
    /// whose DM went away while the app was closed; an empty baseline does the
    /// same, so a first DM that arrives with unread waits for its next
    /// message. Returns whether the tabs changed.
    pub fn observe(&mut self, list: &[(ChannelId, u32)]) -> bool {
        let next: HashMap<ChannelId, u32> = list.iter().copied().collect();
        let before = self.baseline.replace(next.clone()).unwrap_or_default();
        if before.is_empty() {
            let had = self.ids.len();
            let ids = std::mem::take(&mut self.ids);
            self.ids = ids.into_iter().filter(|c| self.listed(*c)).collect();
            return self.ids.len() != had;
        }
        let gone: Vec<ChannelId> = self
            .ids
            .iter()
            .copied()
            .filter(|c| before.contains_key(c) && !next.contains_key(c))
            .collect();
        let risen: Vec<ChannelId> = list
            .iter()
            .filter(|(c, n)| !self.contains(*c) && *n > before.get(c).copied().unwrap_or(0))
            .map(|(c, _)| *c)
            .collect();
        if gone.is_empty() && risen.is_empty() {
            return false;
        }
        let mut ids = risen;
        ids.extend(self.ids.iter().copied().filter(|c| !gone.contains(c)));
        ids.truncate(MAX_OPEN_TABS);
        self.ids = ids;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }

    #[test]
    fn open_keeps_a_place_promote_moves_and_the_oldest_drop() {
        let mut t = DmTabs::default();
        assert!(t.open(c(1)));
        assert!(t.open(c(2)));
        assert!(!t.open(c(1)), "an open tab keeps its place");
        assert_eq!(t.ids(), [c(2), c(1)]);
        assert!(t.promote(c(1)));
        assert!(!t.promote(c(1)));
        assert_eq!(t.ids(), [c(1), c(2)]);
        for n in 10..40 {
            t.open(c(n));
        }
        assert_eq!(t.ids().len(), MAX_OPEN_TABS);
        assert_eq!(t.ids()[0], c(39));
        assert!(!t.contains(c(1)), "the oldest went first");
        assert!(t.close(&[c(39), c(5)]));
        assert!(!t.close(&[c(5)]));
        assert_eq!(t.ids()[0], c(38));
    }

    #[test]
    fn a_tab_moves_to_another_place_and_the_rest_keeps_its_order() {
        let mut t = DmTabs::default();
        assert!(!t.move_to(c(1), 0));
        for n in (1..=4).rev() {
            t.open(c(n));
        }
        assert!(t.move_to(c(1), 2));
        assert_eq!(t.ids(), [c(2), c(3), c(1), c(4)]);
        assert!(t.move_to(c(4), 0));
        assert_eq!(t.ids(), [c(4), c(2), c(3), c(1)]);
        assert!(!t.move_to(c(4), 0), "it is there");
        assert!(!t.move_to(c(4), 4), "no such place");
        assert!(!t.move_to(c(9), 1), "no such tab");
        assert_eq!(t.ids(), [c(4), c(2), c(3), c(1)]);
        // A new one still comes in front.
        t.open(c(5));
        assert_eq!(t.ids()[0], c(5));
    }

    /// Edge case: the counts a sign-in reports open nothing, a later rise
    /// brings a closed tab back on top, and a DM that leaves the list
    /// loses its tab.
    #[test]
    fn a_rise_after_the_first_list_opens_a_tab_and_a_gone_dm_closes_one() {
        let mut t = DmTabs::default();
        assert!(
            !t.observe(&[(c(1), 3), (c(2), 0)]),
            "sign-in counts open nothing"
        );
        assert!(t.ids().is_empty());
        t.open(c(2));
        assert!(
            !t.observe(&[(c(1), 3), (c(2), 1)]),
            "a DM with a tab stays put"
        );
        assert!(t.observe(&[(c(1), 4), (c(2), 1)]));
        assert_eq!(t.ids(), [c(1), c(2)]);
        // Reading it (the count falls) closes nothing.
        assert!(!t.observe(&[(c(1), 0), (c(2), 1)]));
        assert!(t.observe(&[(c(1), 0)]));
        assert_eq!(t.ids(), [c(1)]);
    }

    /// Edge case: after an empty list, a first DM that arrives with unread
    /// waits for its next message.
    #[test]
    fn an_empty_baseline_opens_nothing_for_a_new_dm() {
        let mut t = DmTabs::default();
        assert!(!t.observe(&[]));
        assert!(!t.observe(&[(c(7), 1)]));
        assert!(t.ids().is_empty());
        assert!(t.observe(&[(c(7), 2)]));
        assert_eq!(t.ids(), [c(7)]);
    }

    #[test]
    fn saved_tabs_come_back_behind_new_ones_and_only_for_listed_dms() {
        let mut t = DmTabs::default();
        t.open(c(9));
        assert!(!t.restored());
        assert!(t.restore(&[c(1), c(9), c(2)]) && t.restored());
        assert_eq!(t.ids(), [c(9), c(1), c(2)]);
        // An empty list is no answer yet; the first real one is.
        assert!(!t.observe(&[]));
        assert!(t.observe(&[(c(1), 3), (c(9), 0), (c(4), 2)]));
        assert_eq!(t.ids(), [c(9), c(1)]);

        // The list was there first.
        let mut t = DmTabs::default();
        t.observe(&[(c(1), 0)]);
        assert!(t.restore(&[c(1), c(2)]));
        assert_eq!(t.ids(), [c(1)]);
    }
}
