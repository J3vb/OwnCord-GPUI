//! The songs that media players on this computer are playing, for
//! `Listening to <song>`. The caller decides which player counts; nothing here
//! is kept or logged.
//!
//! - Windows: the list behind the volume flyout (Global System Media Transport
//!   Controls).
//! - Linux: the players on the session bus (MPRIS).
//! - Anything else: none.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src-tauri/src/media_activity.rs`.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(not(any(windows, target_os = "linux")))]
mod other;
#[cfg(not(any(windows, target_os = "linux")))]
use other as os;

/// A song a player is playing right now, as the player tells it.
#[derive(Clone, PartialEq, Eq)]
pub struct PlayingSong {
    /// What the system calls the player: an app id on Windows, the end of its
    /// bus name on Linux. The same on every run.
    pub player_id: String,
    /// What the player calls itself, where the system tells.
    pub player_name: Option<String>,
    /// The song's title; may be empty.
    pub title: String,
    /// Who made it; may be empty.
    pub artist: String,
    /// How far into the song.
    pub position_ms: u64,
    /// How long the song is; 0 when the player does not say.
    pub duration_ms: u64,
}

impl std::fmt::Debug for PlayingSong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlayingSong").finish_non_exhaustive()
    }
}

/// Every song that plays now, the player the system puts first in front.
/// Paused players, players whose id `skip` says yes to and the sounds of this
/// process are left out, and asked nothing more.
///
/// `None` when the system did not answer in time or an earlier read still
/// waits for it, which is not the same as silence. Runs on tokio.
pub async fn playing_songs(skip: fn(&str) -> bool) -> Option<Vec<PlayingSong>> {
    os::playing_songs(skip).await
}

/// Held while Windows is asked, so that reads do not pile up behind a stalled
/// one. One at a time in the whole process.
#[cfg(any(windows, test))]
struct Reading;

#[cfg(any(windows, test))]
static READING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(any(windows, test))]
impl Reading {
    /// `None` while another one is held.
    fn start() -> Option<Self> {
        let free = !READING.swap(true, std::sync::atomic::Ordering::AcqRel);
        // `then_some` would make one here and drop it, which frees the flag (G-660).
        free.then(|| Self)
    }
}

#[cfg(any(windows, test))]
impl Drop for Reading {
    fn drop(&mut self) {
        READING.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Where a song is that plays on since the player last said so: Windows only
/// writes the position down at play, pause and seek. Both times are Windows
/// ticks (100 ns since 1601). No such time, or one in the future, adds nothing.
#[cfg(any(windows, test))]
fn caught_up_position_ms(position_ms: u64, duration_ms: u64, said: i64, now: i64) -> u64 {
    let since = if said <= 0 {
        0
    } else {
        ticks_ms(now.saturating_sub(said))
    };
    within(position_ms.saturating_add(since), duration_ms)
}

/// Windows ticks (100 ns) in milliseconds; 0 for a time before the start.
#[cfg(any(windows, test))]
fn ticks_ms(ticks: i64) -> u64 {
    u64::try_from(ticks / 10_000).unwrap_or(0)
}

/// A position, not past the end of a song whose length is known.
#[cfg(any(windows, target_os = "linux", test))]
fn within(position_ms: u64, duration_ms: u64) -> u64 {
    if duration_ms > 0 {
        position_ms.min(duration_ms)
    } else {
        position_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: i64 = 10_000_000;
    const SAID: i64 = 132_000_000_000_000_000;

    #[test]
    fn a_stalled_read_keeps_every_later_one_out() {
        let stalled = Reading::start();
        assert!(stalled.is_some());
        for _ in 0..3 {
            assert!(Reading::start().is_none());
        }
        drop(stalled);
        assert!(Reading::start().is_some(), "free once it is done");
    }

    #[test]
    fn a_position_catches_up_with_the_time_since_it_was_said() {
        let at = |position, length, now| caught_up_position_ms(position, length, SAID, now);
        assert_eq!(at(10_000, 200_000, SAID + 3 * SECOND), 13_000);
        assert_eq!(at(10_000, 200_000, SAID), 10_000);
        assert_eq!(at(190_000, 200_000, SAID + 60 * SECOND), 200_000);
        assert_eq!(at(250_000, 200_000, SAID), 200_000);
        assert_eq!(at(10_000, 0, SAID + 5 * SECOND), 15_000, "no length known");
        assert_eq!(at(u64::MAX, 0, SAID + SECOND), u64::MAX);
    }

    #[test]
    fn a_missing_or_future_time_adds_nothing() {
        assert_eq!(caught_up_position_ms(10_000, 200_000, 0, SAID), 10_000);
        assert_eq!(caught_up_position_ms(10_000, 200_000, -5, SAID), 10_000);
        assert_eq!(
            caught_up_position_ms(10_000, 200_000, SAID + SECOND, SAID),
            10_000
        );
    }
}
