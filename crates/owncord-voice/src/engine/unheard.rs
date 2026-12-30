//! Whose sound arrives and does not decrypt. No event says so (G-060): the
//! media server hears them, their packets come in, and nothing but silence
//! is decoded. Pure: time is passed in.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use owncord_proto::UserId;
use tokio::time::Instant;

/// How often a call in which somebody speaks is looked at.
pub(crate) const LOOK_EVERY: Duration = Duration::from_secs(1);

/// How long somebody speaks without a sound before the key is asked for
/// again, and as long again before the user is told.
pub(crate) const SILENT_FOR: Duration = Duration::from_secs(3);

/// The key is asked for at most once in this time.
pub(crate) const ASK_EVERY: Duration = Duration::from_secs(10);

/// The quietest sample that is a sound, about -50 dBFS. Whoever the media
/// server hears is well above it.
const SOUND: u16 = 100;

/// Counts the frames of one person that held a sound.
#[derive(Debug, Clone, Default)]
pub(crate) struct Heard(Arc<AtomicU32>);

impl Heard {
    pub(crate) fn note(&self, samples: &[i16]) {
        if samples.iter().any(|s| s.unsigned_abs() >= SOUND) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Whether a track is read for it.
    fn in_use(&self) -> bool {
        Arc::strong_count(&self.0) > 1
    }

    fn count(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Default)]
struct Person {
    heard: Heard,
    /// The count at the last look.
    count: u32,
    /// They spoke at the last look.
    spoke: bool,
    /// How long they spoke since their last sound.
    silent: Duration,
    /// `silent` when the key was asked for because of it.
    asked: Option<Duration>,
}

/// What a look found.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Found {
    /// Ask for the key again, because of these.
    pub(crate) ask: Vec<UserId>,
    /// Everybody whose sound does not decrypt, when that changed.
    pub(crate) told: Option<Arc<[UserId]>>,
}

/// The people with a sound in one room.
#[derive(Debug, Default)]
pub(crate) struct Unheard {
    people: BTreeMap<UserId, Person>,
    looked: Option<Instant>,
    /// When to look next, while somebody speaks.
    due: Option<Instant>,
    asked_at: Option<Instant>,
    /// The packets of all sounds together at the last reading.
    packets: u64,
    /// More of them came since the one before.
    arriving: bool,
    told: Arc<[UserId]>,
}

impl Unheard {
    /// Where the sounds of `user` are counted.
    pub(crate) fn person(&mut self, user: UserId) -> Heard {
        self.people.entry(user).or_default().heard.clone()
    }

    /// Notes how many packets of sound came in since the room was joined.
    pub(crate) fn arrived(&mut self, packets: u64) {
        self.arriving = packets > self.packets;
        self.packets = packets;
    }

    /// The connection was away: whatever was found is forgotten, also by the
    /// client.
    pub(crate) fn reset(&mut self) {
        for p in self.people.values_mut() {
            (p.spoke, p.silent, p.asked) = (false, Duration::ZERO, None);
        }
        self.arriving = false;
        self.due = None;
        self.told = Arc::default();
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.due
    }

    /// Looks at `now`. `speaks` is whether the media server hears somebody
    /// whose sound should be heard here; `None` for who is not in the call.
    pub(crate) fn look(&mut self, now: Instant, speaks: impl Fn(UserId) -> Option<bool>) -> Found {
        let over = (self.looked.replace(now)).map_or(Duration::ZERO, |at| {
            now.saturating_duration_since(at).min(LOOK_EVERY)
        });
        // A track can come before the news that its user joined: they stay
        // while one is read.
        self.people
            .retain(|user, p| speaks(*user).is_some() || p.heard.in_use());
        for (user, p) in &mut self.people {
            let (count, speaking) = (p.heard.count(), speaks(*user));
            if std::mem::replace(&mut p.count, count) != count || speaking.is_none() {
                (p.silent, p.asked) = (Duration::ZERO, None);
            } else if p.spoke && self.arriving {
                p.silent += over;
            }
            p.spoke = speaking == Some(true);
        }
        let mut found = Found::default();
        if self.asked_at.is_none_or(|at| now >= at + ASK_EVERY) {
            for (user, p) in &mut self.people {
                if p.spoke && p.silent >= SILENT_FOR {
                    p.asked.get_or_insert(p.silent);
                    found.ask.push(*user);
                }
            }
            if !found.ask.is_empty() {
                self.asked_at = Some(now);
            }
        }
        let told: Vec<UserId> = (self.people.iter())
            .filter(|(_, p)| p.asked.is_some_and(|at| p.silent >= at + SILENT_FOR))
            .map(|(user, _)| *user)
            .collect();
        if *told != *self.told {
            self.told = Arc::from(told);
            found.told = Some(self.told.clone());
        }
        let watch = !self.told.is_empty() || self.people.values().any(|p| p.spoke);
        self.due = watch.then(|| now + LOOK_EVERY);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uid(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    /// Looks each second for `seconds`, with 7 speaking, and gives what came
    /// at which second.
    fn listen(u: &mut Unheard, t: &mut Instant, seconds: u64) -> Vec<(u64, Found)> {
        (1..=seconds)
            .filter_map(|s| {
                *t += LOOK_EVERY;
                let found = u.look(*t, |_| Some(true));
                (found != Found::default()).then_some((s, found))
            })
            .collect()
    }

    fn asked(users: &[i64]) -> Vec<UserId> {
        users.iter().map(|u| uid(*u)).collect()
    }

    #[test]
    fn somebody_who_speaks_without_a_sound_is_asked_about_and_then_told() {
        let mut t = Instant::now();
        let mut u = Unheard::default();
        let heard = u.person(uid(7));
        u.arrived(50);
        u.look(t, |_| Some(true));
        let found = listen(&mut u, &mut t, 14);
        let ask = || Found {
            ask: asked(&[7]),
            told: None,
        };
        let told = Found {
            ask: Vec::new(),
            told: Some(Arc::from(asked(&[7]))),
        };
        assert_eq!(found, [(3, ask()), (6, told), (13, ask())]);
        // The first sound takes it back.
        heard.note(&[0, 40, -3_000]);
        let found = listen(&mut u, &mut t, 1);
        assert_eq!(found[0].1.told.as_deref(), Some(&[][..]));
    }

    #[test]
    fn a_quiet_person_and_a_connection_that_brings_nothing_are_no_reason() {
        let mut t = Instant::now();
        let mut u = Unheard::default();
        let heard = u.person(uid(7));
        // Nothing arrives at all: the connection is the trouble.
        u.look(t, |_| Some(true));
        assert_eq!(listen(&mut u, &mut t, 10), []);
        // Not speaking.
        u.arrived(50);
        u.look(t, |_| Some(false));
        assert_eq!(u.deadline(), None, "nothing to look at");
        t += Duration::from_secs(60);
        u.look(t, |_| Some(true));
        // One word every two seconds.
        for _ in 0..10 {
            heard.note(&[500]);
            assert_eq!(listen(&mut u, &mut t, 2), []);
        }
        // A hiss is no word.
        heard.note(&[99, -99]);
        assert_eq!(listen(&mut u, &mut t, 3).len(), 1);
    }

    /// Edge case: a track can come before the news that its user joined.
    #[test]
    fn a_track_that_came_before_its_user_is_still_watched() {
        let mut t = Instant::now();
        let mut u = Unheard::default();
        let heard = u.person(uid(7));
        u.arrived(50);
        u.look(t, |_| None);
        assert_eq!(listen(&mut u, &mut t, 7).len(), 2);
        // Gone with their track: forgotten.
        drop(heard);
        assert_eq!(u.look(t, |_| None).told.as_deref(), Some(&[][..]));
        assert!(u.people.is_empty());
    }

    #[test]
    fn who_leaves_and_a_lost_connection_are_forgotten() {
        let mut t = Instant::now();
        let mut u = Unheard::default();
        u.person(uid(7));
        u.person(uid(8));
        u.arrived(50);
        u.look(t, |_| Some(true));
        assert_eq!(listen(&mut u, &mut t, 6).len(), 2);
        let found = u.look(t, |user| (user != uid(7)).then_some(true));
        assert_eq!(found.told, Some(Arc::from(asked(&[8]))));
        u.reset();
        assert_eq!(u.deadline(), None);
        u.look(t, |_| Some(true));
        assert_eq!(listen(&mut u, &mut t, 10), [], "until packets arrive again");
    }
}
