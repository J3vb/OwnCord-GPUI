//! The LiveKit room (livekit =0.13.0, D-07). Room options and the key
//! provider follow the interop probe and the current client's native session
//! (J3vb/OwnCord `Client/src-tauri/src/native_voice/session.rs`, AGPL-3.0).

mod audio_tracks;
mod checked;
mod events;
mod keys;
mod media_room;

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use livekit::e2ee::key_provider::KeyProvider;
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::prelude::{Room, RoomOptions};
use owncord_crypto::KeySlot;
use secrecy::ExposeSecret;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{
    BoxFuture, JoinFailed, Joined, ROOM_EVENT_CAPACITY, Rights, RoomConnector, RoomRequest,
    RoomSignal, receive_sound::SoundReceiver, receive_video::VideoReceiver,
};
use crate::audio::SAMPLE_RATE;
use crate::video::Encoders;

use audio_tracks::{LiveKitMic, LiveKitSound, SourceSink, mic_encoding, sound_options};
pub(super) use checked::{Checked, Subscription, classify_subscription, withdraw};
use checked::{publish, rights, subscribe, unpublish};
use events::forward;
use keys::{SendSlot, key_options, set_key, use_slot};
use media_room::LiveKitRoom;

/// The longest a join may take, signalling retries included.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// The longest leaving a room may take.
pub(crate) const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// The longest publishing a track may take.
pub(crate) const PUBLISH_TIMEOUT: Duration = Duration::from_secs(10);

/// The longest reading the room's counters may take.
pub(crate) const COUNTERS_TIMEOUT: Duration = Duration::from_secs(2);

/// Joins LiveKit rooms through the pinned signalling clients.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct LiveKitConnector;

impl RoomConnector for LiveKitConnector {
    fn clients_ready(&self) -> bool {
        owncord_transport::livekit_clients_ready()
    }

    fn spread(&self, wait: Duration) -> Duration {
        wait.mul_f32(fastrand::f32() / 4.0)
    }

    fn video_formats(&self) -> BoxFuture<Vec<Arc<str>>> {
        Box::pin(crate::video::decodable())
    }

    fn encoders(&self) -> BoxFuture<Encoders> {
        Box::pin(crate::video::encoders())
    }

    fn connect(
        &self,
        request: RoomRequest,
        cancel: CancellationToken,
        stop: CancellationToken,
    ) -> BoxFuture<Result<Joined, JoinFailed>> {
        Box::pin(give_up_join(join(request), cancel, stop))
    }
}

/// How long a given-up join waits for the SDK's own close of the room it
/// may have made (G-214): long enough that it usually covers the close, or
/// briefly when the engine is stopping, to stay in the shutdown budget.
pub(crate) const GIVE_UP_WAIT: Duration = CLOSE_TIMEOUT;
/// The wait when the engine is stopping.
pub(crate) const GIVE_UP_WAIT_STOPPING: Duration = Duration::from_millis(250);

/// Runs `join` until it returns, `cancel` fires or [`CONNECT_TIMEOUT`]
/// passes. Given up, the join future is dropped: the SDK then closes a room
/// it made in a task of its own that cannot be joined from here, and has no
/// time bound of its own; this waits [`GIVE_UP_WAIT`] (which usually covers
/// it), or [`GIVE_UP_WAIT_STOPPING`] once `stop` fired, before it returns.
pub(crate) async fn give_up_join<F>(
    join: F,
    cancel: CancellationToken,
    stop: CancellationToken,
) -> Result<Joined, JoinFailed>
where
    F: Future<Output = Result<Joined, JoinFailed>>,
{
    tokio::select! {
        joined = join => return joined,
        () = cancel.cancelled() => {}
        () = tokio::time::sleep(CONNECT_TIMEOUT) => {}
    }
    let wait = if stop.is_cancelled() {
        GIVE_UP_WAIT_STOPPING
    } else {
        GIVE_UP_WAIT
    };
    tokio::time::sleep(wait).await;
    Err(JoinFailed)
}

/// What a room receives beside the microphones.
#[derive(Default)]
struct Receivers {
    video: VideoReceiver,
    sounds: SoundReceiver,
}

async fn join(request: RoomRequest) -> Result<Joined, JoinFailed> {
    let (room, events, rights) = open(request).await?;
    Ok(Joined {
        room: Box::new(room),
        events,
        rights,
    })
}

/// How a room is joined, but for its keys.
fn room_options(rejoin: bool) -> RoomOptions {
    let mut options = RoomOptions::default();
    options.single_peer_connection = false;
    // Only what this client plays is received (see `subscribe`).
    options.auto_subscribe = false;
    // Copies of the camera that nobody draws are not encoded.
    options.dynacast = true;
    if rejoin {
        options.join_retries = 0;
    }
    options
}

async fn open(
    request: RoomRequest,
) -> Result<(LiveKitRoom, mpsc::Receiver<RoomSignal>, Rights), JoinFailed> {
    let RoomRequest {
        url,
        token,
        mut keys,
        send,
        rejoin,
    } = request;
    // `with_shared_key` fills slot 0, so slot 0's key goes first.
    keys.sort_by_key(|k| k.slot.index());
    let (first, rest) = keys.split_first().ok_or(JoinFailed)?;
    let provider = KeyProvider::with_shared_key(key_options(), first.material.to_vec());
    if first.slot != KeySlot::Zero && !set_key(&provider, first.slot, &first.material) {
        return Err(JoinFailed);
    }
    for k in rest {
        if !set_key(&provider, k.slot, &k.material) {
            return Err(JoinFailed);
        }
    }
    drop(keys);

    let mut options = room_options(rejoin);
    // Frame E2EE only: `encryption` would also encrypt data channels, which
    // livekit-client's e2ee path does not speak (G-058).
    #[expect(deprecated, reason = "G-058: frame-only E2EE needs the `e2ee` field")]
    {
        options.e2ee = Some(E2eeOptions {
            encryption_type: EncryptionType::Gcm,
            key_provider: provider.clone(),
        });
    }
    let (room, events) = Room::connect(url.as_str(), token.0.expose_secret(), options)
        .await
        .map_err(|_| JoinFailed)?;
    room.e2ee_manager().set_enabled(true);
    let room = Arc::new(room);
    let send = Arc::new(SendSlot::new(send));
    send.apply(None, |slot| use_slot(&room, &provider, slot));
    let checked = Checked::default();
    let receivers = Arc::new(Receivers::default());
    // Read before the events: a change since then is one of them.
    let rights = room
        .local_participant()
        .permission()
        .map_or(Rights::ALL, |p| {
            rights(p.can_publish, &p.can_publish_sources)
        });
    let (tx, rx) = mpsc::channel(ROOM_EVENT_CAPACITY);
    let forward = tokio::spawn(forward(
        events,
        tx,
        room.clone(),
        provider.clone(),
        send.clone(),
        checked.clone(),
        receivers.clone(),
    ));
    let room = LiveKitRoom {
        room,
        provider,
        send,
        checked,
        receivers,
        forward: Mutex::new(Some(forward)),
    };
    Ok((room, rx, rights))
}

/// The sample rate as libwebrtc's stream takes it.
#[expect(clippy::cast_possible_wrap, reason = "48 000 fits i32")]
const SAMPLE_RATE_I32: i32 = SAMPLE_RATE as i32;

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod real_server_tests;

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;

    async fn given_up_after(stopping: bool) -> Duration {
        let (cancel, stop) = (CancellationToken::new(), CancellationToken::new());
        cancel.cancel();
        if stopping {
            stop.cancel();
        }
        let start = tokio::time::Instant::now();
        let result = give_up_join(std::future::pending(), cancel, stop).await;
        assert!(result.is_err());
        start.elapsed()
    }

    #[test]
    fn a_rejoin_asks_the_server_once() {
        assert_eq!(room_options(true).join_retries, 0);
        assert!(room_options(false).join_retries > 0);
        let wait = Duration::from_secs(4);
        for _ in 0..100 {
            assert!(LiveKitConnector.spread(wait) <= wait / 4);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_given_up_join_waits_briefly_when_the_engine_stops() {
        assert_eq!(given_up_after(false).await, GIVE_UP_WAIT);
        assert_eq!(given_up_after(true).await, GIVE_UP_WAIT_STOPPING);
    }

    #[tokio::test(start_paused = true)]
    async fn a_hung_join_is_given_up_at_the_connect_bound() {
        let start = tokio::time::Instant::now();
        let result = give_up_join(
            std::future::pending(),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await;
        assert!(result.is_err());
        assert_eq!(start.elapsed(), CONNECT_TIMEOUT + GIVE_UP_WAIT);
    }
}
