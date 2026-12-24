//! The certificates the user trusts, for the settings (UI-191).

use std::rc::Rc;
use std::sync::Arc;

use gpui::App;
use owncord_client::types::PinStore;
use owncord_client::{ClientHandle, Persistence, ProfileStore};
use owncord_services::{TrustedServer, TrustedServers, init_trusted_servers};

struct Certificates {
    pins: Arc<PinStore>,
    profiles: Arc<ProfileStore>,
    /// Ends what is connected to a server.
    disconnect: Box<dyn Fn(&str)>,
}

/// Gives the settings what `kept` holds.
pub(crate) fn init(kept: &Persistence, client: ClientHandle, cx: &mut App) {
    let certificates = Certificates {
        pins: Arc::clone(&kept.pins),
        profiles: Arc::clone(&kept.profiles),
        disconnect: Box::new(move |key| client.certificate_forgotten(key)),
    };
    init_trusted_servers(Rc::new(certificates), cx);
}

impl TrustedServers for Certificates {
    fn list(&self) -> Vec<TrustedServer> {
        let mut pins = self.pins.snapshot().certs;
        let mut all: Vec<TrustedServer> = (self.profiles.list().iter())
            .filter_map(|server| {
                Some(TrustedServer {
                    fingerprint: pins.remove(&server.key)?,
                    key: Arc::from(&*server.key),
                    saved: Some((server.shown_name().to_owned(), server.address.clone())),
                })
            })
            .collect();
        all.extend(pins.into_iter().map(|(key, fingerprint)| TrustedServer {
            key: key.into(),
            saved: None,
            fingerprint,
        }));
        all
    }

    fn forget(&self, key: &str) {
        self.pins.forget_entry(key);
        (self.disconnect)(key);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use owncord_client::types::PinSnapshot;

    use super::*;

    #[test]
    fn a_server_that_left_the_list_stays_and_each_can_be_forgotten() {
        let print = |n: u8| vec![format!("{n:02x}"); 32].join(":");
        let certs = [("b.example", 1), ("a.example", 2), ("gone.example", 3)]
            .map(|(key, n)| (key.to_owned(), print(n)));
        let snapshot = PinSnapshot {
            certs: certs.into(),
            ..PinSnapshot::default()
        };
        let profiles = ProfileStore::new(None);
        for key in ["b.example", "unseen.example", "a.example"] {
            profiles.remember(key, key, "me", None, 0).unwrap();
        }
        let ended = Rc::new(RefCell::new(Vec::new()));
        let all = Certificates {
            pins: Arc::new(PinStore::from_snapshot(snapshot, None).unwrap()),
            profiles: Arc::new(profiles),
            disconnect: Box::new({
                let ended = Rc::clone(&ended);
                move |key| ended.borrow_mut().push(key.to_owned())
            }),
        };
        let keys = || {
            let list = all.list().into_iter();
            list.map(|s| (s.key.to_string(), s.saved.is_some()))
                .collect::<Vec<_>>()
        };
        let row = |key: &str, saved| (key.to_owned(), saved);
        assert_eq!(
            keys(),
            [
                row("b.example", true),
                row("a.example", true),
                row("gone.example", false)
            ]
        );
        all.forget("gone.example");
        all.forget("b.example");
        assert_eq!(keys(), [row("a.example", true)]);
        assert_eq!(*ended.borrow(), ["gone.example", "b.example"]);
    }
}
