//! What a row or a search hit works out from a message's text, kept so it is
//! worked out once and not on every draw (PERF: a row is drawn many times).

use std::borrow::Borrow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;

/// The most kept: far more than a window shows. Past it, all start over.
const ROOM: usize = 512;

pub(crate) struct Memo<K, V>(RefCell<HashMap<K, V>>);

impl<K, V> Default for Memo<K, V> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<K: Eq + Hash, V: Clone> Memo<K, V> {
    /// What `key` gave before, if `good` still takes it, else what `make`
    /// gives now.
    pub(crate) fn get<Q>(
        &self,
        key: &Q,
        good: impl FnOnce(&V) -> bool,
        make: impl FnOnce() -> V,
    ) -> V
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ToOwned<Owned = K> + ?Sized,
    {
        if let Some(value) = self.0.borrow().get(key).filter(|v| good(v)) {
            return value.clone();
        }
        let value = make();
        let mut kept = self.0.borrow_mut();
        if kept.len() >= ROOM {
            kept.clear();
        }
        kept.insert(key.to_owned(), value.clone());
        value
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{Memo, ROOM};

    #[test]
    fn a_value_is_made_once_until_it_is_no_longer_good() {
        let memo: Memo<String, u32> = Memo::default();
        let made = Cell::new(0);
        let make = || {
            made.set(made.get() + 1);
            made.get()
        };
        assert_eq!(memo.get("a", |_| true, make), 1);
        assert_eq!(memo.get("a", |_| true, make), 1);
        assert_eq!(memo.get("a", |_| false, make), 2);
        for i in 0..ROOM {
            memo.get(&i.to_string(), |_| true, || 0);
        }
        assert!(memo.0.borrow().len() <= ROOM);
    }
}
