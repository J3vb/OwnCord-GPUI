//! Several clients through a server that relays between them.

use super::*;

#[derive(Default)]
struct Provider {
    slots: [Option<Vec<u8>>; 2],
    send: usize,
}

impl Provider {
    fn apply(&mut self, a: &Action) {
        match a {
            Action::SetKey {
                slot,
                material,
                send,
            } => {
                let i = usize::from(slot.index());
                self.slots[i] = Some(material.expose().to_vec());
                if *send {
                    self.send = i;
                }
            }
            Action::SendWith(s) => self.send = usize::from(s.index()),
            Action::ClearKeys => *self = Self::default(),
            _ => {}
        }
    }

    fn sending(&self) -> Option<&Vec<u8>> {
        self.slots[self.send].as_ref()
    }
}

struct Node {
    c: Client,
    keys: Provider,
    failed: Option<E2eeFailure>,
}

/// Relays like the server: announces to everyone else in the call (stored
/// for late joiners), offers only from the lowest id to a member.
struct Net {
    now: Instant,
    nodes: BTreeMap<UserId, Node>,
    roster: BTreeSet<UserId>,
    stored: BTreeMap<UserId, PeerAnnounce>,
    inbox: VecDeque<(UserId, Input)>,
}

impl Net {
    fn new() -> Self {
        Self {
            now: t0(),
            nodes: BTreeMap::new(),
            roster: BTreeSet::new(),
            stored: BTreeMap::new(),
            inbox: VecDeque::new(),
        }
    }

    fn join(&mut self, id: i64) {
        let id = uid(id);
        self.nodes.entry(id).or_insert_with(|| Node {
            c: client(id.get()),
            keys: Provider::default(),
            failed: None,
        });
        self.roster.insert(id);
        let role = if self.roster.first() == Some(&id) {
            KeyRole::Holder
        } else {
            KeyRole::Member
        };
        for other in self.roster.iter().filter(|o| **o != id) {
            self.inbox.push_back((*other, Input::PeerJoined(id)));
        }
        self.inbox.push_back((id, Input::JoinStarted { role }));
        self.inbox
            .push_back((id, Input::Roster(self.roster.iter().copied().collect())));
        for (user, a) in &self.stored {
            if *user != id {
                self.inbox.push_back((id, Input::Announce(a.clone())));
            }
        }
        self.run();
    }

    fn leave(&mut self, id: i64) {
        let id = uid(id);
        self.roster.remove(&id);
        self.stored.remove(&id);
        self.inbox.push_back((id, Input::Ended));
        for other in &self.roster {
            self.inbox.push_back((*other, Input::PeerLeft(id)));
        }
        self.run();
    }

    fn resume(&mut self, id: i64) {
        self.inbox.push_back((uid(id), Input::Resumed));
        self.run();
    }

    fn run(&mut self) {
        while let Some((to, input)) = self.inbox.pop_front() {
            let Some(node) = self.nodes.get_mut(&to) else {
                continue;
            };
            let out = node.c.m.handle(self.now, input);
            for a in &out {
                node.keys.apply(a);
                match a {
                    Action::Failed(why) => node.failed = Some(*why),
                    Action::Send(frame @ OutboundSignal::Announce { .. }) => {
                        let pa = as_peer_announce(to, frame);
                        self.stored.insert(to, pa.clone());
                        for other in self.roster.iter().filter(|o| **o != to) {
                            self.inbox.push_back((*other, Input::Announce(pa.clone())));
                        }
                    }
                    Action::Send(OutboundSignal::Offer {
                        target,
                        encrypted_key,
                        iv,
                    }) if self.roster.first() == Some(&to) && self.roster.contains(target) => {
                        self.inbox.push_back((
                            *target,
                            Input::Offer(PeerOffer {
                                from: to,
                                encrypted_key: encrypted_key.clone(),
                                iv: iv.clone(),
                            }),
                        ));
                    }
                    _ => {}
                }
            }
        }
    }

    fn advance(&mut self, by: Duration) {
        self.now += by;
        let ids: Vec<UserId> = self.nodes.keys().copied().collect();
        for id in ids {
            self.inbox.push_back((id, Input::Tick));
        }
        self.run();
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            self.advance(KEY_SWITCH_DELAY);
        }
    }

    /// Everyone in the call sends with one and the same key.
    fn agreed_key(&self) -> Vec<u8> {
        let mut keys = self.roster.iter().map(|id| {
            let n = &self.nodes[id];
            assert_eq!(n.failed, None, "{id:?} failed");
            assert!(n.c.m.is_secured(), "{id:?} waits for a key");
            n.keys.sending().cloned().expect("a key")
        });
        let first = keys.next().unwrap();
        for k in keys {
            assert_eq!(k, first);
        }
        first
    }
}

#[test]
fn clients_agree_on_one_key_through_joins_a_holder_leave_and_a_resume() {
    let mut net = Net::new();
    net.join(1);
    net.join(2);
    net.join(3);
    net.settle();
    let k1 = net.agreed_key();

    // The holder leaves: 2 takes over and rotates; 3 follows.
    net.leave(1);
    net.settle();
    assert_eq!(net.nodes[&uid(2)].c.m.role(), Some(KeyRole::Holder));
    let k2 = net.agreed_key();
    assert_ne!(k1, k2);

    // A lower id joins: it becomes the holder and 2 stands down.
    net.join(1);
    net.settle();
    assert_eq!(net.nodes[&uid(2)].c.m.role(), Some(KeyRole::Member));
    let k3 = net.agreed_key();
    assert_ne!(k2, k3);

    // A member resumes; the periodic rotation still reaches everyone.
    net.resume(3);
    net.settle();
    assert_eq!(net.agreed_key(), k3);
    net.advance(ROTATION_INTERVAL);
    net.settle();
    let k4 = net.agreed_key();
    assert_ne!(k3, k4);

    // A member leaves: membership forward secrecy.
    net.leave(3);
    net.settle();
    assert_ne!(net.agreed_key(), k4);
}

#[test]
fn a_resumed_holder_keeps_everyone_on_its_key() {
    let mut net = Net::new();
    net.join(1);
    net.join(2);
    net.settle();
    let k = net.agreed_key();
    net.resume(1);
    net.resume(2);
    net.settle();
    assert_eq!(net.agreed_key(), k);
}

#[test]
fn somebody_new_has_the_key_in_a_moment_and_a_new_holders_reaches_all_at_once() {
    let mut net = Net::new();
    net.join(2);
    net.join(3);
    assert!(!net.nodes[&uid(3)].c.m.is_secured());
    net.advance(SHOWN_BEFORE_KEY);
    let k = net.agreed_key();
    // No time passes for the one who brings the key along.
    net.join(1);
    assert_eq!(net.nodes[&uid(1)].c.m.role(), Some(KeyRole::Holder));
    assert_ne!(net.agreed_key(), k);
}
