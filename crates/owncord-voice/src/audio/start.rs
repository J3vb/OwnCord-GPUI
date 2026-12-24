//! Starts a capture stream without waiting for ever. cpal's PulseAudio start
//! waits for the first sound with no limit, so a source that takes the stream
//! and never sends anything (a Bluetooth headset whose call profile did not
//! start) would hold the thread that opens it for good.
//!
//! The rules follow J3vb/OwnCord
//! `Client/src-tauri/src/native_voice/capture.rs` (`start_within`,
//! AGPL-3.0): the start runs on a thread of its own, which is left behind
//! when it takes too long, and at most [`MAX_STUCK`] times on one device.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SendError, sync_channel};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use owncord_voice_api::DeviceId;

use super::backend::BackendError;

/// The starts that may wait on one device after their caller gave up. Each is
/// a thread with an open stream, and it can last as long as the connection to
/// the sound server.
const MAX_STUCK: usize = 2;

/// The starts nobody waits for any more, on one device.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stuck(Arc<AtomicUsize>);

impl Stuck {
    /// The count of `device`, shared by everything that opens it.
    pub(crate) fn on(device: &DeviceId) -> Self {
        static DEVICES: LazyLock<Mutex<HashMap<DeviceId, Stuck>>> = LazyLock::new(Mutex::default);
        let mut devices = DEVICES.lock().unwrap_or_else(PoisonError::into_inner);
        devices.entry(device.clone()).or_default().clone()
    }

    /// Fails while the device has as many of them as it may have.
    pub(crate) fn check(&self) -> Result<(), BackendError> {
        if self.0.load(Ordering::Acquire) < MAX_STUCK {
            Ok(())
        } else {
            Err(BackendError("sent no sound the last times".into()))
        }
    }
}

/// Runs `play` on `stream` and gives up after `limit`. A start that was given
/// up closes its stream once it does come through.
pub(crate) fn start_within<S: Send + 'static>(
    stream: S,
    limit: Duration,
    stuck: &Stuck,
    play: impl FnOnce(&S) -> Result<(), BackendError> + Send + 'static,
) -> Result<S, BackendError> {
    // No room in the channel: a start either reaches its caller or gets its
    // stream back.
    let (tx, rx) = sync_channel(0);
    let left = stuck.clone();
    std::thread::Builder::new()
        .name("oc-audio-start".into())
        .spawn(move || {
            let started = play(&stream).map(|()| stream);
            if let Err(SendError(late)) = tx.send(started) {
                drop(late);
                left.0.fetch_sub(1, Ordering::AcqRel);
            }
        })
        .map_err(|e| BackendError(format!("starting: {e}")))?;
    match rx.recv_timeout(limit) {
        Ok(started) => started,
        Err(RecvTimeoutError::Disconnected) => Err(BackendError("the start ended early".into())),
        Err(RecvTimeoutError::Timeout) => {
            // Counted while `rx` still lives, so before the thread uncounts it.
            stuck.0.fetch_add(1, Ordering::AcqRel);
            Err(BackendError("sent no sound in time".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, SyncSender};
    use std::time::Instant;

    use super::*;

    /// Tells when it is closed.
    struct Stream(SyncSender<()>);

    impl Drop for Stream {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    /// A start that waits for a first sound; the sender ends the wait.
    fn waiting(stuck: &Stuck) -> (Result<Stream, BackendError>, SyncSender<()>, Receiver<()>) {
        let (sound, first) = sync_channel::<()>(1);
        let (closed_tx, closed) = sync_channel(2);
        let limit = Duration::from_millis(20);
        let started = start_within(Stream(closed_tx), limit, stuck, move |_| {
            let _ = first.recv();
            Ok(())
        });
        (started, sound, closed)
    }

    #[test]
    fn a_start_that_works_hands_its_stream_back_and_one_that_fails_closes_it() {
        let stuck = Stuck::default();
        let (tx, closed) = sync_channel(2);
        let long = Duration::from_secs(60);
        let open = start_within(Stream(tx.clone()), long, &stuck, |_| Ok(()));
        assert!(open.is_ok() && closed.try_recv().is_err());
        drop(open);
        assert!(closed.try_recv().is_ok());
        let failed = start_within(Stream(tx), long, &stuck, |_| Err(BackendError("no".into())));
        assert_eq!(failed.err(), Some(BackendError("no".into())));
        assert!(closed.recv_timeout(long).is_ok());
        assert!(stuck.check().is_ok());
    }

    /// Edge case: the first sound comes long after the caller gave up.
    #[test]
    fn a_start_without_a_sound_is_given_up_and_closes_when_the_sound_comes() {
        let stuck = Stuck::default();
        let (first, sound, closed) = waiting(&stuck);
        assert!(first.is_err());
        assert!(stuck.check().is_ok(), "one more try");
        let (second, _keep, _) = waiting(&stuck);
        assert!(second.is_err());
        assert!(stuck.check().is_err(), "no third one is left behind");
        assert!(closed.try_recv().is_err(), "the start still holds it");
        sound.send(()).unwrap();
        assert!(closed.recv_timeout(Duration::from_secs(10)).is_ok());
        let until = Instant::now() + Duration::from_secs(10);
        while stuck.check().is_err() {
            assert!(Instant::now() < until, "the device works again");
            std::thread::yield_now();
        }
    }

    #[test]
    fn each_device_has_a_count_of_its_own() {
        let of = |id: &str| Stuck::on(&DeviceId(Arc::from(id)));
        let kept: Vec<_> = (0..MAX_STUCK).map(|_| waiting(&of("headset"))).collect();
        assert!(of("headset").check().is_err());
        assert!(of("laptop").check().is_ok());
        drop(kept);
    }
}
