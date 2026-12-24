// Ported from J3vb/OwnCord (AGPL-3.0), Client/src-tauri/src/external_content.rs
// at c3477503efaf6f982c526e99558ea17a44bd0d13, adapted for several servers
// shown at once (D-159).

//! The pooled HTTP clients, one per partition, host and vetted address set.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::time::Duration;

use super::MAX_CLIENTS;

/// A client answers only for the partition, host, port and addresses in its
/// key, so a pooled connection is always to an address in the hop's current
/// vetted answer (a changed DNS answer gets a new client, never an old
/// connection) and never shared between partitions.
pub(super) type ClientKey = (String, String, u16, Vec<SocketAddr>);

/// How long an unused connection stays open.
pub(super) const CLIENT_IDLE: Duration = Duration::from_secs(30);

pub(super) struct Clients {
    /// Least recently used first.
    pub(super) order: VecDeque<ClientKey>,
    pub(super) by_key: HashMap<ClientKey, reqwest::Client>,
}

impl Clients {
    pub(super) fn new() -> Self {
        Self {
            order: VecDeque::new(),
            by_key: HashMap::new(),
        }
    }

    pub(super) fn get(&mut self, key: &ClientKey) -> Option<reqwest::Client> {
        let client = self.by_key.get(key)?.clone();
        if let Some(at) = self.order.iter().position(|k| k == key)
            && let Some(used) = self.order.remove(at)
        {
            self.order.push_back(used);
        }
        Some(client)
    }

    pub(super) fn insert(&mut self, key: ClientKey, client: reqwest::Client) {
        if self.by_key.insert(key.clone(), client).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > MAX_CLIENTS {
            if let Some(oldest) = self.order.pop_front() {
                self.by_key.remove(&oldest);
            }
        }
    }

    pub(super) fn drop_partition(&mut self, partition: &str) {
        self.order.retain(|k| k.0 != partition);
        self.by_key.retain(|k, _| k.0 != partition);
    }
}
