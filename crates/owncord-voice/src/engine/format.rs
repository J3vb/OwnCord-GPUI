//! The format this client's video goes out in: one everybody in the call can
//! show. With end-to-end encryption nothing on the way converts it.
//!
//! The rules and times follow the current client (J3vb/OwnCord
//! `Client/src/features/voice/codecSwitch.ts`, AGPL-3.0). Pure: time is
//! passed in.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use owncord_proto::{ChannelId, UserId};
use owncord_voice_api::{VideoFormat, VoiceInboundEvent};
use tokio::time::Instant;

/// The wait before a change to VP8, so that somebody who joins has said what
/// they can show.
pub(crate) const DOWN_AFTER: Duration = Duration::from_millis(1500);

/// How long everybody must be able to show the better format before it is
/// used again.
pub(crate) const UP_AFTER: Duration = Duration::from_secs(10);

/// The shortest time from one change to a change back up.
pub(crate) const UP_GAP: Duration = Duration::from_secs(30);

/// What a client shows that did not say.
const BASELINE: [VideoFormat; 2] = [VideoFormat::Vp8, VideoFormat::H264];

/// The others in the call and what they can show.
#[derive(Debug)]
pub(super) struct Viewers {
    me: UserId,
    members: HashSet<UserId>,
    said: HashMap<UserId, Vec<Arc<str>>>,
}

impl Viewers {
    pub(super) fn new(me: UserId) -> Self {
        Self {
            me,
            members: HashSet::new(),
            said: HashMap::new(),
        }
    }

    /// Takes in one event of the call in `channel`.
    pub(super) fn note(&mut self, channel: ChannelId, event: &VoiceInboundEvent) {
        match event {
            VoiceInboundEvent::State(p) if p.channel == channel => {
                self.members.insert(p.user);
            }
            VoiceInboundEvent::State(p) => self.left(p.user),
            VoiceInboundEvent::Left { channel: c, user } if *c == channel => self.left(*user),
            VoiceInboundEvent::Roster {
                channel: c,
                participants,
            } if *c == channel => {
                self.members = participants.iter().map(|p| p.user).collect();
                self.said.retain(|user, _| self.members.contains(user));
            }
            VoiceInboundEvent::Resync {
                channel: c,
                participants,
                announces,
                ..
            } if *c == channel => {
                self.members = participants.iter().map(|p| p.user).collect();
                self.said = announces
                    .iter()
                    .map(|a| (a.user, a.video_decode.clone()))
                    .collect();
            }
            VoiceInboundEvent::Announce(a) => {
                self.said.insert(a.user, a.video_decode.clone());
            }
            _ => {}
        }
    }

    fn left(&mut self, user: UserId) {
        self.members.remove(&user);
        self.said.remove(&user);
    }

    /// Whether everybody shows `format`.
    pub(super) fn show(&self, format: VideoFormat) -> bool {
        let others = self.members.iter().filter(|user| **user != self.me);
        others
            .map(|user| self.said.get(user).filter(|said| !said.is_empty()))
            .all(|said| match said {
                Some(said) => said.iter().any(|name| **name == *format.name()),
                None => BASELINE.contains(&format),
            })
    }
}

/// The format of one video while it is on.
#[derive(Debug, Default)]
pub(super) struct FormatPick {
    /// What the user (or the engine for them) prefers, and what is sent.
    now: Option<(VideoFormat, VideoFormat)>,
    /// The change that is planned.
    next: Option<(VideoFormat, Instant)>,
    changed_at: Option<Instant>,
}

impl FormatPick {
    /// The format to send at `at`, when `preferred` is and everybody shows
    /// it or not.
    pub(super) fn pick(&mut self, preferred: VideoFormat, shown: bool, at: Instant) -> VideoFormat {
        let best = if shown { preferred } else { VideoFormat::Vp8 };
        let sent = match self.now {
            Some((was, sent)) if was == preferred => sent,
            // It starts, or the user chose: at once.
            _ => return self.change(preferred, best),
        };
        if best == sent {
            self.next = None;
            return sent;
        }
        let due = match self.next {
            Some((next, due)) if next == best => due,
            _ => {
                let due = if best == VideoFormat::Vp8 {
                    at + DOWN_AFTER
                } else {
                    let gap = self.changed_at.map(|c| c + UP_GAP);
                    gap.map_or(at + UP_AFTER, |gap| gap.max(at + UP_AFTER))
                };
                self.next = Some((best, due));
                due
            }
        };
        if at < due {
            return sent;
        }
        self.changed_at = Some(at);
        self.change(preferred, best)
    }

    fn change(&mut self, preferred: VideoFormat, to: VideoFormat) -> VideoFormat {
        self.now = Some((preferred, to));
        self.next = None;
        to
    }

    /// When the planned change is due.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.next.map(|(_, due)| due)
    }
}

#[cfg(test)]
mod tests {
    use owncord_voice_api::{PeerAnnounce, VoiceParticipant};

    use super::VideoFormat::{H264, Vp8, Vp9};
    use super::*;

    fn uid(id: i64) -> UserId {
        UserId::new(id).unwrap()
    }

    fn channel(id: i64) -> ChannelId {
        ChannelId::new(id).unwrap()
    }

    fn member(user: i64) -> VoiceParticipant {
        VoiceParticipant {
            channel: channel(10),
            user: uid(user),
            muted: false,
            deafened: false,
            server_muted: false,
            server_deafened: false,
            camera: false,
            screenshare: false,
        }
    }

    fn announce(user: i64, formats: &[&str]) -> PeerAnnounce {
        PeerAnnounce {
            user: uid(user),
            public_key: "".into(),
            signature: "".into(),
            identity_public_key: None,
            video_decode: formats.iter().map(|f| Arc::from(*f)).collect(),
            key_slots: true,
            bound_offers: true,
        }
    }

    #[test]
    fn a_format_is_shown_when_everybody_in_the_call_shows_it() {
        let mut viewers = Viewers::new(uid(2));
        let mut note = |event| {
            viewers.note(channel(10), &event);
            [Vp8, H264, Vp9].map(|f| viewers.show(f))
        };
        let state = |user| VoiceInboundEvent::State(member(user));
        let all = |f: &[&str], user| VoiceInboundEvent::Announce(announce(user, f));
        assert_eq!(note(state(2)), [true; 3], "alone");
        // Until they say more, and for a client that never does.
        assert_eq!(note(state(3)), [true, true, false]);
        assert_eq!(note(all(&["vp8", "h264", "vp9"], 3)), [true; 3]);
        assert_eq!(note(all(&[], 4)), [true; 3], "not in the call");
        assert_eq!(note(state(4)), [true, true, false]);
        assert_eq!(note(all(&["vp8", "vp9"], 4)), [true, false, true]);
        let moved = VoiceParticipant {
            channel: channel(11),
            ..member(4)
        };
        assert_eq!(note(VoiceInboundEvent::State(moved)), [true; 3]);
        let resync = VoiceInboundEvent::Resync {
            channel: channel(10),
            participants: vec![member(2), member(5)],
            announces: vec![announce(5, &["vp8"])],
            lost: false,
        };
        assert_eq!(note(resync), [true, false, false]);
        let left = VoiceInboundEvent::Left {
            channel: channel(10),
            user: uid(5),
        };
        assert_eq!(note(left), [true; 3]);
    }

    #[test]
    fn a_change_down_is_quick_and_one_up_waits_until_it_lasts() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut pick = FormatPick::default();
        assert_eq!(pick.pick(Vp9, true, at(0)), Vp9);
        assert_eq!(pick.deadline(), None);

        // Somebody joins, and says a moment later that they show it.
        assert_eq!(pick.pick(Vp9, false, at(1_000)), Vp9);
        assert_eq!(pick.deadline(), Some(at(2_500)));
        assert_eq!(pick.pick(Vp9, true, at(1_200)), Vp9);
        assert_eq!(pick.deadline(), None);

        // Somebody who cannot.
        assert_eq!(pick.pick(Vp9, false, at(5_000)), Vp9);
        assert_eq!(pick.pick(Vp9, false, at(6_500)), Vp8);

        // They leave, come back, and leave for good.
        assert_eq!(pick.pick(Vp9, true, at(7_000)), Vp8);
        assert_eq!(pick.deadline(), Some(at(36_500)), "30 s after the last");
        assert_eq!(pick.pick(Vp9, false, at(30_000)), Vp8);
        assert_eq!(pick.pick(Vp9, true, at(31_000)), Vp8);
        assert_eq!(pick.deadline(), Some(at(41_000)), "10 s without them");
        assert_eq!(pick.pick(Vp9, true, at(41_000)), Vp9);
    }

    #[test]
    fn the_user_s_own_choice_counts_at_once() {
        let now = Instant::now();
        let mut pick = FormatPick::default();
        assert_eq!(pick.pick(Vp8, true, now), Vp8);
        assert_eq!(pick.pick(H264, true, now), H264);
        assert_eq!(pick.pick(Vp9, false, now), Vp8);
        assert_eq!(pick.deadline(), None);
    }
}
