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
/// for late joiners), offers only from the lowest id to a member. Who is away
/// lost the connection and keeps their place: the roster lists them, nothing
/// reaches or leaves them, and they do not count as the lowest id.
struct Net {
    now: Instant,
    nodes: BTreeMap<UserId, Node>,
    roster: BTreeSet<UserId>,
    away: BTreeSet<UserId>,
    /// Whose connection is dead without the server knowing: nobody else may
    /// give out the key.
    dead: Option<UserId>,
    stored: BTreeMap<UserId, PeerAnnounce>,
    inbox: VecDeque<(UserId, Input)>,
}

impl Net {
    fn new() -> Self {
        Self {
            now: t0(),
            nodes: BTreeMap::new(),
            roster: BTreeSet::new(),
            away: BTreeSet::new(),
            dead: None,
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
        let role = if self.holder() == Some(id) {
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
        self.send_stored(id);
        self.run();
    }

    /// The lowest id with a connection.
    fn holder(&self) -> Option<UserId> {
        (self.dead).or_else(|| self.roster.difference(&self.away).next().copied())
    }

    /// The announces of the others who have a connection.
    fn send_stored(&mut self, to: UserId) {
        for (user, a) in &self.stored {
            if *user != to && !self.away.contains(user) {
                self.inbox.push_back((to, Input::Announce(a.clone())));
            }
        }
    }

    fn away(&mut self, id: i64) {
        self.away.insert(uid(id));
    }

    /// Back within the time the server keeps the place: the client hears who
    /// came and went, and the stored announces go both ways.
    fn back(&mut self, id: i64) {
        let id = uid(id);
        self.away.remove(&id);
        self.inbox.push_back((id, Input::Resumed));
        for user in self.nodes.keys().filter(|user| **user != id) {
            let input = if self.roster.contains(user) {
                Input::PeerJoined(*user)
            } else {
                Input::PeerLeft(*user)
            };
            self.inbox.push_back((id, input));
        }
        self.send_stored(id);
        let own = self.stored[&id].clone();
        for other in self.roster.iter().filter(|o| **o != id) {
            self.inbox.push_back((*other, Input::Announce(own.clone())));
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
            let holds = self.holder() == Some(to);
            let Some(node) = self.nodes.get_mut(&to) else {
                continue;
            };
            let away = self.away.contains(&to);
            if away && !matches!(input, Input::Tick) {
                continue;
            }
            let out = node.c.m.handle(self.now, input);
            for a in &out {
                node.keys.apply(a);
                match a {
                    Action::Failed(why) => node.failed = Some(*why),
                    Action::Send(_) if away => {}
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
                    }) if holds && self.roster.contains(target) => {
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

    /// Everyone in the call who has a connection sends with one and the same
    /// key.
    fn agreed_key(&self) -> Vec<u8> {
        let mut keys = self.roster.difference(&self.away).map(|id| {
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

/// Somebody joins while the holder is away for a moment and makes a key of
/// their own. Once the holder is back, the lower id of the two holds the key,
/// and everybody who was given both follows.
#[test]
fn everybody_follows_a_holder_that_was_away_for_a_moment() {
    for (first, meanwhile) in [(1, 2), (2, 1)] {
        for one_leaves in [false, true] {
            let mut net = Net::new();
            for id in [first, 3, 4, 5] {
                net.join(id);
            }
            net.settle();
            let k1 = net.agreed_key();
            net.away(first);
            net.join(meanwhile);
            net.advance(KEY_SWITCH_DELAY);
            let k2 = net.agreed_key();
            assert_ne!(k1, k2);
            if one_leaves {
                net.leave(5);
                net.advance(KEY_SWITCH_DELAY);
                assert_ne!(net.agreed_key(), k2);
            }
            net.back(first);
            net.settle();
            let now = net.agreed_key();
            if one_leaves {
                assert!(now != k1 && now != k2, "{first}, {meanwhile}");
            } else {
                assert_eq!(now, if first < meanwhile { k1 } else { k2 });
            }
        }
    }
}

/// The holder that comes back need not be the lowest id the others know: that
/// one can be away itself.
#[test]
fn everybody_follows_a_holder_that_is_back_before_a_lower_one() {
    let mut net = Net::new();
    for id in [1, 8, 9] {
        net.join(id);
    }
    net.settle();
    let k1 = net.agreed_key();
    net.away(1);
    net.join(2);
    net.advance(SHOWN_BEFORE_KEY);
    let k2 = net.agreed_key();
    net.away(2);
    net.join(3);
    net.advance(SHOWN_BEFORE_KEY);
    assert!(![&k1, &k2].contains(&&net.agreed_key()));
    net.back(2);
    net.advance(SHOWN_BEFORE_KEY);
    assert_eq!(net.agreed_key(), k2);
    net.back(1);
    net.settle();
    assert_eq!(net.agreed_key(), k1);
}

/// The holder's connection is gone, and the server takes a while to notice:
/// whoever joins meanwhile has the key once it does.
#[test]
fn somebody_can_join_while_the_holders_connection_is_gone() {
    let mut net = Net::new();
    net.join(1);
    net.join(2);
    net.settle();
    net.away(1);
    // For the server the dead connection is still the holder's.
    net.dead = Some(uid(1));
    net.join(3);
    for _ in 0..40 {
        net.advance(Duration::from_secs(1));
        assert_eq!(net.nodes[&uid(3)].failed, None);
        assert!(!net.nodes[&uid(3)].c.m.is_secured());
    }
    net.dead = None;
    net.leave(1);
    net.settle();
    net.agreed_key();
    assert_eq!(net.nodes[&uid(2)].c.m.role(), Some(KeyRole::Holder));
}

/// Somebody's sound does not decrypt: whoever of the two has another key than
/// the holder ends up with the holder's, whoever notices.
#[test]
fn a_client_that_hears_nothing_gets_everybody_on_one_key() {
    for notices in [1, 2, 3] {
        let mut net = Net::new();
        for id in [1, 2, 3] {
            net.join(id);
        }
        net.settle();
        let k = net.agreed_key();
        // An offer of a new key gets lost on its way to 2.
        net.away(2);
        net.now += ROTATION_INTERVAL;
        for id in [1, 3] {
            net.inbox.push_back((uid(id), Input::Tick));
        }
        net.run();
        net.away.clear();
        net.settle();
        let sends = |net: &Net, id: i64| net.nodes[&uid(id)].keys.sending().cloned();
        assert_eq!(sends(&net, 2), Some(k));
        assert_ne!(sends(&net, 1), sends(&net, 2));
        assert_eq!(sends(&net, 1), sends(&net, 3));
        let silent = match notices {
            1 => vec![uid(2)],
            2 => vec![uid(1), uid(3)],
            _ => vec![uid(2)],
        };
        net.inbox
            .push_back((uid(notices), Input::NotDecrypted(silent)));
        if notices == 3 {
            // 2 hears nobody either.
            let silent = vec![uid(1), uid(3)];
            net.inbox.push_back((uid(2), Input::NotDecrypted(silent)));
        }
        net.run();
        net.settle();
        net.agreed_key();
    }
}
