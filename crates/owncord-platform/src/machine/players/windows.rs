//! Windows: Global System Media Transport Controls, one session per app that
//! shows media controls. What fails halfway (an app that closes) drops that one
//! session.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/media_activity/win.rs`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

use super::{PlayingSong, caught_up_position_ms, ticks_ms};
use crate::windows::com::Com;

/// The longest a caller waits; the read itself may go on behind it.
const DEADLINE: Duration = Duration::from_secs(3);
/// Ticks between 1601, where a `DateTime` starts, and 1970.
const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;

/// The session manager, asked for once. A failed request is not kept.
static MANAGER: Mutex<Option<Manager>> = Mutex::new(None);
/// Set while a read runs, so that reads do not pile up behind a stalled one.
static READING: AtomicBool = AtomicBool::new(false);

struct Reading;

impl Reading {
    fn start() -> Option<Self> {
        (!READING.swap(true, Ordering::AcqRel)).then_some(Self)
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        READING.store(false, Ordering::Release);
    }
}

pub(super) async fn playing_songs(skip: fn(&str) -> bool) -> Option<Vec<PlayingSong>> {
    let reading = Reading::start()?;
    let read = tokio::task::spawn_blocking(move || {
        let _reading = reading;
        let _com = Com::start();
        sessions(skip)
    });
    tokio::time::timeout(DEADLINE, read).await.ok()?.ok()?
}

fn kept() -> std::sync::MutexGuard<'static, Option<Manager>> {
    MANAGER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The kept manager, or a new one. The lock is not held while Windows is asked.
fn manager() -> Option<Manager> {
    if let Some(manager) = kept().clone() {
        return Some(manager);
    }
    let manager = Manager::RequestAsync()
        .and_then(|asked| asked.join())
        .ok()?;
    *kept() = Some(manager.clone());
    Some(manager)
}

/// Every playing session, the one Windows shows first in front.
fn sessions(skip: fn(&str) -> bool) -> Option<Vec<PlayingSong>> {
    let manager = manager()?;
    let Ok(sessions) = manager.GetSessions() else {
        // It may have gone stale: the next read asks for a new one.
        *kept() = None;
        return None;
    };
    let first = manager
        .GetCurrentSession()
        .and_then(|session| session.SourceAppUserModelId())
        .map(|id| id.to_string())
        .ok();
    let now = now_ticks();
    let mut playing: Vec<PlayingSong> = sessions
        .into_iter()
        .filter_map(|session| song(&session, skip, now))
        .collect();
    playing.sort_by_key(|song| first.as_deref() != Some(song.player_id.as_str()));
    Some(playing)
}

fn song(session: &Session, skip: fn(&str) -> bool, now: i64) -> Option<PlayingSong> {
    let player_id = session.SourceAppUserModelId().ok()?.to_string();
    if skip(&player_id) || session.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? != Status::Playing
    {
        return None;
    }
    let about = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let mut artist = about.Artist().ok()?.to_string();
    if artist.trim().is_empty() {
        artist = about.AlbumArtist().ok()?.to_string();
    }
    let times = session.GetTimelineProperties().ok()?;
    let start = times.StartTime().ok()?.Duration;
    let duration_ms = ticks_ms(times.EndTime().ok()?.Duration.saturating_sub(start));
    let position_ms = ticks_ms(times.Position().ok()?.Duration.saturating_sub(start));
    let said = times.LastUpdatedTime().ok()?.UniversalTime;
    Some(PlayingSong {
        player_id,
        player_name: None,
        title: about.Title().ok()?.to_string(),
        artist,
        position_ms: caught_up_position_ms(position_ms, duration_ms, said, now),
        duration_ms,
    })
}

/// Now, in ticks since 1601.
fn now_ticks() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_nanos() / 100).ok())
        .unwrap_or(0)
        .saturating_add(UNIX_EPOCH_TICKS)
}
