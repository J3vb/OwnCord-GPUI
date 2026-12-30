//! Who speaks in the call: the media server's speaker detection, a short
//! hold so a ring does not blink off between words, and the ring each
//! member reports for itself (`voice_speaking`), which replaces the
//! detection for that member while it counts.
//!
//! Ported from J3vb/OwnCord `Client/src/lib/voice/roomSpeakers.ts`
//! (AGPL-3.0). Here a member's mute comes from the voice roster instead of
//! the room's track, so a lit report that arrives ahead of the unmute shows
//! as soon as the roster says so, without a recheck timer. Pure: time is
//! passed in.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use owncord_proto::UserId;
use owncord_voice_api::VoiceParticipant;
use tokio::time::Instant;

/// A speaker the media server drops stays lit this long.
pub(crate) const SPEAKER_HOLD: Duration = Duration::from_millis(200);

/// A member's own report counts this long: a lit ring is repeated every
/// second, so three missed repeats end it.
pub(crate) const REPORT_TTL: Duration = Duration::from_secs(3);

/// One other member of the call.
#[derive(Debug, Default)]
struct Peer {
    /// Muted by themselves or a moderator: never lit.
    muted: bool,
    /// The media server hears them.
    detected: bool,
    /// Not heard any more, still lit until then.
    hold_until: Option<Instant>,
    /// What they reported for themselves, and until when it counts.
    report: Option<(bool, Instant)>,
}

impl Peer {
    fn lit(&self) -> bool {
        !self.muted
            && match self.report {
                Some((speaking, _)) => speaking,
                None => self.detected || self.hold_until.is_some(),
            }
    }

    /// Forgets everything heard from or about them.
    fn hush(&mut self) {
        self.detected = false;
        self.hold_until = None;
        self.report = None;
    }
}

/// The rings of one call.
#[derive(Debug)]
pub(crate) struct Speakers {
    me: UserId,
    /// The media server hears this client.
    me_detected: bool,
    me_hold_until: Option<Instant>,
    /// Everyone else the roster shows in the call.
    peers: HashMap<UserId, Peer>,
    /// Everyone the media server hears, whatever the roster says: the two
    /// come over different connections, so a detection can be ahead of the
    /// join or the unmute it belongs to.
    heard: Vec<UserId>,
    /// The set last handed out.
    shown: Arc<[UserId]>,
}

impl Speakers {
    pub(crate) fn new(me: UserId) -> Self {
        Self {
            me,
            me_detected: false,
            me_hold_until: None,
            peers: HashMap::new(),
            heard: Vec::new(),
            shown: Arc::from([]),
        }
    }

    /// The whole roster of the call's channel.
    pub(crate) fn roster(&mut self, members: &[VoiceParticipant]) {
        self.peers
            .retain(|user, _| members.iter().any(|p| p.user == *user));
        for p in members {
            self.member(p);
        }
    }

    /// One member joined the call or changed.
    pub(crate) fn member(&mut self, p: &VoiceParticipant) {
        if p.user == self.me {
            return;
        }
        let muted = p.muted || p.server_muted;
        let known = self.peers.get(&p.user).map(|peer| peer.muted);
        let peer = self.peers.entry(p.user).or_default();
        if muted && !peer.muted {
            peer.hush();
        }
        if !muted && known != Some(false) {
            peer.detected = self.heard.contains(&p.user);
        }
        peer.muted = muted;
    }

    /// A member left the call.
    pub(crate) fn left(&mut self, user: UserId) {
        self.peers.remove(&user);
    }

    /// Everyone the media server hears now.
    pub(crate) fn detected(&mut self, users: &[UserId], now: Instant) {
        let hold = now + SPEAKER_HOLD;
        let me = users.contains(&self.me);
        note(me, &mut self.me_detected, &mut self.me_hold_until, hold);
        for (user, peer) in &mut self.peers {
            let heard = users.contains(user);
            note(heard, &mut peer.detected, &mut peer.hold_until, hold);
        }
        self.heard = users.to_vec();
    }

    /// A member's report about itself; one from nobody in the call is
    /// ignored (it is repeated while lit).
    pub(crate) fn report(&mut self, user: UserId, speaking: Option<bool>, now: Instant) {
        if let Some(peer) = self.peers.get_mut(&user) {
            peer.report = speaking.map(|on| (on, now + REPORT_TTL));
        }
    }

    /// Whether the media server hears `user` now, if they are in the call.
    pub(crate) fn heard(&self, user: UserId) -> Option<bool> {
        self.peers.get(&user).map(|p| p.detected && !p.muted)
    }

    /// The room is new or came back: "stopped" updates sent meanwhile never
    /// arrive, so everything heard before is dropped. The client forgot who
    /// spoke as well, so the next lit set is new to it.
    pub(crate) fn reset(&mut self) {
        self.shown = Arc::from([]);
        self.me_detected = false;
        self.me_hold_until = None;
        self.heard.clear();
        self.peers.values_mut().for_each(Peer::hush);
    }

    /// When a hold or a report runs out next.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.peers
            .values()
            .flat_map(|p| [p.hold_until, p.report.map(|(_, until)| until)])
            .chain([self.me_hold_until])
            .flatten()
            .min()
    }

    /// Everyone lit at `now`, when that differs from the last answer.
    /// `me` is this client's own ring where its gate decides it, else the
    /// detection counts for this user too unless `me_muted`.
    pub(crate) fn update(
        &mut self,
        me: Option<bool>,
        me_muted: bool,
        now: Instant,
    ) -> Option<Arc<[UserId]>> {
        let ran_out = |until: Instant| until <= now;
        if self.me_hold_until.is_some_and(ran_out) {
            self.me_hold_until = None;
        }
        for peer in self.peers.values_mut() {
            if peer.hold_until.is_some_and(ran_out) {
                peer.hold_until = None;
            }
            if peer.report.is_some_and(|(_, until)| ran_out(until)) {
                peer.report = None;
            }
        }
        let me_lit = !me_muted && me.unwrap_or(self.me_detected || self.me_hold_until.is_some());
        let mut lit: Vec<UserId> = self
            .peers
            .iter()
            .filter(|(_, p)| p.lit())
            .map(|(user, _)| *user)
            .chain(me_lit.then_some(self.me))
            .collect();
        lit.sort_unstable();
        if *lit == *self.shown {
            return None;
        }
        self.shown = Arc::from(lit);
        Some(self.shown.clone())
    }
}

/// Folds one detection into a speaker's state.
fn note(heard: bool, detected: &mut bool, hold_until: &mut Option<Instant>, hold: Instant) {
    if heard {
        *hold_until = None;
    } else if *detected {
        *hold_until = Some(hold);
    }
    *detected = heard;
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::ChannelId;

    const ME: i64 = 1;

    fn uid(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn member(user: i64, muted: bool) -> VoiceParticipant {
        VoiceParticipant {
            channel: ChannelId::new(10).unwrap(),
            user: uid(user),
            muted,
            deafened: false,
            server_muted: false,
            server_deafened: false,
            camera: false,
            screenshare: false,
        }
    }

    fn call(peers: &[i64]) -> Speakers {
        let mut s = Speakers::new(uid(ME));
        let members: Vec<_> = peers.iter().map(|u| member(*u, false)).collect();
        s.roster(&members);
        s
    }

    fn ids(set: Option<Arc<[UserId]>>) -> Option<Vec<i64>> {
        set.map(|s| s.iter().map(|u| u.get()).collect())
    }

    #[test]
    fn a_detected_speaker_is_held_briefly_after_the_server_drops_them() {
        let t = Instant::now();
        let mut s = call(&[2, 3]);
        s.detected(&[uid(3), uid(2), uid(9)], t);
        assert_eq!(ids(s.update(None, false, t)), Some(vec![2, 3]), "not 9");
        s.detected(&[uid(3)], t);
        assert_eq!(s.update(None, false, t), None, "2 is held");
        assert_eq!(s.deadline(), Some(t + SPEAKER_HOLD));
        assert_eq!(ids(s.update(None, false, t + SPEAKER_HOLD)), Some(vec![3]));
        assert_eq!(s.deadline(), None);
    }

    #[test]
    fn a_report_replaces_the_detection_until_it_runs_out() {
        let t = Instant::now();
        let mut s = call(&[2]);
        s.detected(&[uid(2)], t);
        s.report(uid(2), Some(false), t);
        assert_eq!(s.update(None, false, t), None, "their own dark wins");
        assert_eq!(
            ids(s.update(None, false, t + REPORT_TTL)),
            Some(vec![2]),
            "then the detection counts again"
        );
        s.report(uid(2), Some(false), t);
        assert_eq!(ids(s.update(None, false, t)), Some(vec![]));
        s.report(uid(2), None, t);
        assert_eq!(ids(s.update(None, false, t)), Some(vec![2]));
        // Nobody can light someone who is not in the call.
        s.report(uid(7), Some(true), t);
        assert_eq!(s.update(None, false, t), None);
    }

    #[test]
    fn a_muted_or_departed_member_is_dark_at_once() {
        let t = Instant::now();
        let mut s = call(&[2, 3]);
        s.detected(&[uid(2), uid(3)], t);
        s.report(uid(3), Some(true), t);
        assert_eq!(ids(s.update(None, false, t)), Some(vec![2, 3]));
        s.member(&member(2, true));
        s.left(uid(3));
        assert_eq!(ids(s.update(None, false, t)), Some(vec![]));
        // A detection that trails the mute does not light them again.
        s.detected(&[uid(2)], t);
        assert_eq!(s.update(None, false, t), None);
        // A lit report ahead of the unmute shows with the unmute.
        s.report(uid(2), Some(true), t);
        assert_eq!(s.update(None, false, t), None);
        s.member(&member(2, false));
        assert_eq!(ids(s.update(None, false, t)), Some(vec![2]));
        // After a rejoin the client starts from nobody, and is told again.
        s.reset();
        assert_eq!(s.update(None, false, t), None);
        s.detected(&[uid(2)], t);
        assert_eq!(ids(s.update(None, false, t)), Some(vec![2]));
    }

    #[test]
    fn a_detection_ahead_of_the_roster_counts_once_it_catches_up() {
        let t = Instant::now();
        let mut s = call(&[2]);
        s.member(&member(2, true));
        // 2 unmuted and 3 joined, and the media server knew first.
        s.detected(&[uid(2), uid(3)], t);
        assert_eq!(s.update(None, false, t), None);
        s.member(&member(2, false));
        s.member(&member(3, false));
        assert_eq!(ids(s.update(None, false, t)), Some(vec![2, 3]));
        // Not when they stopped before it did.
        s.member(&member(2, true));
        s.detected(&[], t);
        s.member(&member(2, false));
        let later = t + SPEAKER_HOLD;
        assert_eq!(ids(s.update(None, false, later)), Some(vec![]));
    }

    #[test]
    fn this_users_ring_follows_the_gate_else_the_detection() {
        let t = Instant::now();
        let mut s = call(&[]);
        s.detected(&[uid(ME)], t);
        assert_eq!(s.update(Some(false), false, t), None);
        assert_eq!(ids(s.update(None, false, t)), Some(vec![ME]));
        assert_eq!(ids(s.update(Some(true), true, t)), Some(vec![]));
    }
}
