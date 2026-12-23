//! What opened invite links said about certificates of servers not used yet
//! (TLS-4). In memory only; [`crate::PinStore`] asks it about a first use.
//!
//! After J3vb/OwnCord `Client/src-tauri/src/invite_vouch.rs`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a link vouches: enough to read the form and sign up.
pub(crate) const VOUCH_FOR: Duration = Duration::from_secs(30 * 60);

/// Most servers held; the oldest goes first.
const MAX_VOUCHES: usize = 8;

/// Server key to the fingerprint named for it and when.
#[derive(Default)]
pub(crate) struct Vouches(HashMap<String, (String, Instant)>);

impl Vouches {
    /// Notes `fingerprint` for `key`, in place of an earlier one.
    pub(crate) fn add(&mut self, key: &str, fingerprint: &str, now: Instant) {
        self.0.retain(|_, (_, at)| live(*at, now));
        if !self.0.contains_key(key) && self.0.len() >= MAX_VOUCHES {
            let oldest = self.0.iter().min_by_key(|(_, (_, at))| *at);
            if let Some(oldest) = oldest.map(|(k, _)| k.clone()) {
                self.0.remove(&oldest);
            }
        }
        self.0.insert(key.to_owned(), (fingerprint.to_owned(), now));
    }

    /// Whether `fingerprint` is vouched for at `key`.
    pub(crate) fn holds(&self, key: &str, fingerprint: &str, now: Instant) -> bool {
        (self.0.get(key)).is_some_and(|(fp, at)| fp == fingerprint && live(*at, now))
    }

    /// Drops what is held for `key`.
    pub(crate) fn remove(&mut self, key: &str) {
        self.0.remove(key);
    }
}

fn live(at: Instant, now: Instant) -> bool {
    now.saturating_duration_since(at) < VOUCH_FOR
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_goes_when_there_are_too_many() {
        let start = Instant::now();
        let mut held = Vouches::default();
        for i in 0..=MAX_VOUCHES {
            let at = start + Duration::from_secs(i as u64);
            held.add(&format!("s{i}"), "fp", at);
        }
        let now = start + Duration::from_secs(60);
        assert!(!held.holds("s0", "fp", now));
        assert!((1..=MAX_VOUCHES).all(|i| held.holds(&format!("s{i}"), "fp", now)));
    }
}
