//! Who is in the call, and from that who holds the key (`e2eeLeave.ts`).

use std::collections::BTreeSet;
use std::time::Instant;

use owncord_proto::UserId;
use owncord_voice_api::KeyRole;

use super::{
    Action, E2eeMachine, KeySource, RESUME_CONFIRM_WAIT, cap_roster, lowest_id, retire, stand_down,
};

impl<K: KeySource> E2eeMachine<K> {
    pub(super) fn snapshot(&mut self, now: Instant, list: Vec<UserId>, out: &mut Vec<Action>) {
        let me = self.me;
        let mut next: BTreeSet<UserId> = list.into_iter().filter(|u| *u != me).collect();
        cap_roster(&mut next);
        let gone: BTreeSet<UserId> = match &self.join {
            Some(j) => j
                .roster
                .iter()
                .chain(j.announces.keys())
                .chain(j.peers.keys())
                .filter(|u| !next.contains(u))
                .copied()
                .collect(),
            None => return,
        };
        let mut had_key = false;
        for user in gone {
            had_key |= self.forget(user, out);
        }
        self.with_join(|j| {
            j.roster = next;
            j.snapshot_seen = true;
        });
        self.derive_role(now, had_key, out);
    }

    /// Drops everything held for a departed peer; true if it held a key.
    pub(super) fn forget(&mut self, user: UserId, out: &mut Vec<Action>) -> bool {
        let Some(j) = self.join.as_mut() else {
            return false;
        };
        j.announces.remove(&user);
        if j.trust.remove(&user).is_some() {
            out.push(Action::PeerGone(user));
        }
        j.queue.retain(|q| q.target != user);
        match j.peers.remove(&user) {
            Some(peer) => {
                retire(j, user, peer.public_key);
                true
            }
            None => false,
        }
    }

    /// Lowest user id of the roster, the verified announcers and this user
    /// takes the key over (an announce can come before its sender's state);
    /// that needs a full roster. A holder stands down only for a lower id
    /// whose announce verified: the roster also lists members who are away
    /// for the moment, and they hand out no key. A holder whose keyed peer
    /// left rotates (membership forward secrecy); a member then expects a
    /// new key and announces again if none comes.
    pub(super) fn derive_role(
        &mut self,
        now: Instant,
        keyed_peer_left: bool,
        out: &mut Vec<Action>,
    ) {
        let me = self.me;
        let Some(j) = self.join.as_mut() else { return };
        match j.role {
            KeyRole::Member if j.snapshot_seen && lowest_id(j, me) == me => {
                j.role = KeyRole::Holder;
                self.rotate(now, out);
            }
            KeyRole::Holder if j.peers.keys().next().is_some_and(|user| *user < me) => {
                stand_down(j);
            }
            KeyRole::Holder if keyed_peer_left => self.rotate(now, out),
            KeyRole::Member if keyed_peer_left => {
                // A check already waiting for this key keeps its time.
                if let Some(room) = &j.room
                    && j.confirm.is_none_or(|(_, serial)| serial != room.serial)
                {
                    j.confirm = Some((now + RESUME_CONFIRM_WAIT, room.serial));
                }
            }
            KeyRole::Member | KeyRole::Holder => {}
        }
    }
}
