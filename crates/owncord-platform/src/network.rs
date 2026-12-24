//! Hears when this computer gets a network back.
//!
//! "Back" is a new address other machines can reach: that is what a cable, a
//! Wi-Fi network or a VPN brings, and on both systems it comes after the link
//! itself. Addresses that go away say nothing here; a connection finds that
//! out by itself.

use std::net::IpAddr;

use netwatcher::Update;

/// The system's own network watch. Dropping it ends the watch.
pub struct NetworkWatch {
    _system: netwatcher::WatchHandle,
}

impl std::fmt::Debug for NetworkWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetworkWatch").finish_non_exhaustive()
    }
}

impl NetworkWatch {
    /// Calls `is_back` on a thread of the system's own for each network that
    /// comes; `None` when the system offers no watch. Reads the addresses, so
    /// it blocks.
    pub fn start(mut is_back: impl FnMut() + Send + 'static) -> Option<Self> {
        netwatcher::watch_interfaces_with_callback(move |update| {
            if brings_a_network(&update) {
                is_back();
            }
        })
        .inspect_err(|e| tracing::warn!(error = %e, "network changes are not watched"))
        .ok()
        .map(|system| Self { _system: system })
    }
}

/// Whether `update` adds an address that leads somewhere. The first update
/// lists the addresses there already are.
fn brings_a_network(update: &Update) -> bool {
    !update.is_initial && update.addrs_added().any(|(_, a)| leads_out(a.ip))
}

/// Neither this computer itself nor an address a link gives itself before
/// (or without) a network.
fn leads_out(ip: IpAddr) -> bool {
    !match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_link_local() || v4.is_unspecified(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unicast_link_local() || v6.is_unspecified(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    use netwatcher::{InterfaceDiff, IpRecord, UpdateDiff};

    fn change(added: &[&str], removed: &[&str]) -> Update {
        let records = |ips: &[&str]| {
            ips.iter()
                .map(|ip| IpRecord {
                    ip: ip.parse().unwrap(),
                    prefix_len: 24,
                })
                .collect()
        };
        let mut diff = UpdateDiff::default();
        diff.modified.insert(
            2,
            InterfaceDiff {
                addrs_added: records(added),
                addrs_removed: records(removed),
                ..InterfaceDiff::default()
            },
        );
        Update {
            is_initial: false,
            interfaces: HashMap::new(),
            diff,
        }
    }

    #[test]
    fn a_new_address_is_a_network_and_a_lost_or_local_one_is_not() {
        for ip in ["192.168.1.20", "10.8.0.2", "2001:db8::5", "fd00::5"] {
            assert!(brings_a_network(&change(&[ip], &[])), "{ip}");
            assert!(!brings_a_network(&change(&[], &[ip])), "{ip} lost");
        }
        for ip in ["127.0.0.1", "169.254.10.1", "::1", "fe80::1"] {
            assert!(!brings_a_network(&change(&[ip], &[])), "{ip}");
        }
    }

    #[test]
    fn the_addresses_at_the_start_are_no_news() {
        let start = Update {
            is_initial: true,
            ..change(&["192.168.1.20"], &[])
        };
        assert!(!brings_a_network(&start));
    }
}
