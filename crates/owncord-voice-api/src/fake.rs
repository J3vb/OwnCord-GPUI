//! `FakeVoiceEngine`: records directives and emits scripted outputs, for
//! client, view-model, UI and feature tests (section 2.4: no test outside
//! `owncord-voice` links libwebrtc).

use crate::devices::{DeviceInfo, MicLevel, TalkGate};
use crate::directive::VoiceDirective;
use crate::engine::{EngineBusy, OutputClosed, VoiceEngine, VoiceOutputSender};
use crate::output::VoiceOutput;
use crate::security::{CallSecurity, IdentitySecret, PinBook, PinRead, PinWrite};
use crate::video::VideoViews;
use owncord_proto::UserId;
use secrecy::SecretSlice;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Most directives the fake keeps; older ones are dropped (tests look at the
/// recent ones, and memory stays bounded in long property tests).
const MAX_RECORDED: usize = 4096;

#[derive(Debug, Default)]
struct Inner {
    directives: Mutex<VecDeque<VoiceDirective>>,
    devices: Mutex<Vec<DeviceInfo>>,
    mic_level: Mutex<Option<MicLevel>>,
    mic_preview_failed: AtomicBool,
    talk: Mutex<TalkGate>,
    busy: AtomicBool,
    closes: AtomicUsize,
    videos: VideoViews,
}

/// A voice engine that does nothing but record and replay.
#[derive(Debug, Clone)]
pub struct FakeVoiceEngine {
    inner: Arc<Inner>,
    outputs: VoiceOutputSender,
}

impl FakeVoiceEngine {
    /// A fake that sends its scripted outputs to `outputs`.
    pub fn new(outputs: VoiceOutputSender) -> Self {
        Self {
            inner: Arc::default(),
            outputs,
        }
    }

    /// Every directive submitted so far (up to the last 4,096), oldest first.
    pub fn directives(&self) -> Vec<VoiceDirective> {
        self.inner
            .directives
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    /// Removes and returns the recorded directives.
    pub fn take_directives(&self) -> Vec<VoiceDirective> {
        self.inner
            .directives
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect()
    }

    /// Makes `submit` answer [`EngineBusy`] while `busy` is set.
    pub fn set_busy(&self, busy: bool) {
        self.inner.busy.store(busy, Ordering::SeqCst);
    }

    /// Sets the device list `devices()` returns.
    pub fn set_devices(&self, devices: Vec<DeviceInfo>) {
        *self
            .inner
            .devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = devices;
    }

    /// Sets what `mic_preview_failed()` returns.
    pub fn set_mic_preview_failed(&self, failed: bool) {
        self.inner
            .mic_preview_failed
            .store(failed, Ordering::SeqCst);
    }

    /// Sets the level `mic_level()` returns.
    pub fn set_mic_level(&self, level: Option<MicLevel>) {
        *self
            .inner
            .mic_level
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = level;
    }

    /// The gate last set.
    pub fn talk(&self) -> TalkGate {
        *self
            .inner
            .talk
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Emits an output as the real engine would.
    pub async fn emit(&self, output: VoiceOutput) -> Result<(), OutputClosed> {
        self.outputs.send(output).await
    }

    /// How many times `close` was called.
    pub fn close_count(&self) -> usize {
        self.inner.closes.load(Ordering::SeqCst)
    }
}

impl VoiceEngine for FakeVoiceEngine {
    fn submit(&self, directive: VoiceDirective) -> Result<(), EngineBusy> {
        if self.inner.busy.load(Ordering::SeqCst) {
            return Err(EngineBusy);
        }
        let mut list = self
            .inner
            .directives
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if list.len() >= MAX_RECORDED {
            list.pop_front();
        }
        list.push_back(directive);
        Ok(())
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        self.inner
            .devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn video(&self) -> VideoViews {
        self.inner.videos.clone()
    }

    fn mic_level(&self) -> Option<MicLevel> {
        *self
            .inner
            .mic_level
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn mic_preview_failed(&self) -> bool {
        self.inner.mic_preview_failed.load(Ordering::SeqCst)
    }

    fn set_talk(&self, gate: TalkGate) {
        *self
            .inner
            .talk
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = gate;
    }

    fn close(&self) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        self.inner.closes.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {})
    }
}

/// An in-memory [`PinBook`] for tests.
#[derive(Debug, Default)]
pub struct MemoryPinBook {
    pins: Mutex<HashMap<UserId, Arc<str>>>,
    /// When set, every read is `Unavailable` and every write refused.
    pub broken: AtomicBool,
}

impl PinBook for MemoryPinBook {
    fn read(&self, user: UserId) -> PinRead {
        if self.broken.load(Ordering::Relaxed) {
            return PinRead::Unavailable;
        }
        self.pins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&user)
            .map_or(PinRead::Unpinned, |p| PinRead::Pinned(p.clone()))
    }

    fn write(&self, user: UserId, expected: Option<Arc<str>>, new: Arc<str>) -> PinWrite {
        if self.broken.load(Ordering::Relaxed) {
            return PinWrite::Refused;
        }
        let mut pins = self.pins.lock().unwrap_or_else(PoisonError::into_inner);
        if pins.get(&user) != expected.as_ref() {
            return PinWrite::Conflict;
        }
        pins.insert(user, new);
        PinWrite::Stored
    }
}

/// PKCS#8 of a P-256 key generated once for tests only; it protects nothing.
/// Its public key (base64) is [`TEST_IDENTITY_PUBLIC`].
const TEST_IDENTITY_PKCS8: [u8; 138] = [
    48, 129, 135, 2, 1, 0, 48, 19, 6, 7, 42, 134, 72, 206, 61, 2, 1, 6, 8, 42, 134, 72, 206, 61, 3,
    1, 7, 4, 109, 48, 107, 2, 1, 1, 4, 32, 205, 68, 185, 103, 146, 70, 198, 226, 242, 225, 7, 228,
    158, 192, 50, 163, 101, 49, 90, 139, 81, 173, 65, 200, 17, 182, 116, 104, 51, 145, 164, 67,
    161, 68, 3, 66, 0, 4, 70, 176, 34, 72, 67, 222, 62, 202, 80, 110, 128, 124, 141, 170, 192, 254,
    55, 89, 249, 92, 188, 146, 120, 57, 228, 239, 138, 31, 99, 252, 206, 239, 66, 142, 58, 212, 15,
    133, 7, 218, 4, 105, 208, 202, 255, 14, 92, 138, 242, 240, 154, 252, 191, 32, 248, 111, 88, 23,
    233, 234, 13, 46, 209, 197,
];

/// The public half of the key [`test_security`] uses.
pub const TEST_IDENTITY_PUBLIC: &str =
    "BEawIkhD3j7KUG6AfI2qwP43WflcvJJ4OeTvih9j/M7vQo461A+FB9oEadDK/w5civLwmvy/IPhvWBfp6g0u0cU=";

/// A [`CallSecurity`] for tests: a fixed test identity key and empty
/// in-memory pins.
pub fn test_security(me: UserId) -> CallSecurity {
    CallSecurity {
        me,
        identity: IdentitySecret::new(SecretSlice::from(TEST_IDENTITY_PKCS8.to_vec())),
        pins: Arc::new(MemoryPinBook::default()),
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;
    use crate::call::{EngineState, JoinAttempt, VoiceOwner};
    use crate::devices::DeviceSelection;
    use crate::engine::output_channel;
    use crate::output::VoiceOutputKind;
    use owncord_proto::{ChannelId, RequestId, SessionId};

    fn owner() -> VoiceOwner {
        VoiceOwner {
            session_id: SessionId::new(1).unwrap(),
            channel: ChannelId::new(10).unwrap(),
            join_attempt: JoinAttempt(1),
            request_id: RequestId::from_random_bytes([3; 16]),
        }
    }

    #[tokio::test]
    async fn records_directives_and_replays_outputs() {
        let (tx, mut rx) = output_channel();
        let engine = FakeVoiceEngine::new(tx);
        let dyn_engine: &dyn VoiceEngine = &engine;
        dyn_engine
            .submit(VoiceDirective::SetDevices(DeviceSelection::default()))
            .unwrap();
        assert_eq!(engine.directives().len(), 1);

        engine.set_busy(true);
        assert_eq!(
            dyn_engine.submit(VoiceDirective::SetDevices(DeviceSelection::default())),
            Err(EngineBusy)
        );
        assert_eq!(engine.take_directives().len(), 1);
        assert!(engine.directives().is_empty());

        engine
            .emit(VoiceOutput {
                owner: owner(),
                kind: VoiceOutputKind::State(EngineState::Connecting),
            })
            .await
            .unwrap();
        let out = rx.recv().await.unwrap();
        assert_eq!(out.owner, owner());

        dyn_engine.close().await;
        assert_eq!(engine.close_count(), 1);
    }

    #[test]
    fn recording_is_bounded() {
        let (tx, _rx) = output_channel();
        let engine = FakeVoiceEngine::new(tx);
        for _ in 0..(MAX_RECORDED + 10) {
            engine
                .submit(VoiceDirective::SetDevices(DeviceSelection::default()))
                .unwrap();
        }
        assert_eq!(engine.directives().len(), MAX_RECORDED);
    }

    /// Two writers that read the same entry: the second gets `Conflict` and
    /// the first one's write stays.
    #[test]
    fn pin_writes_are_compare_and_swap() {
        let book = MemoryPinBook::default();
        let user = UserId::new(5).unwrap();
        let a: Arc<str> = Arc::from("A");
        let b: Arc<str> = Arc::from("B");
        assert!(matches!(book.read(user), PinRead::Unpinned));
        assert!(matches!(
            book.write(user, None, a.clone()),
            PinWrite::Stored
        ));
        assert!(matches!(
            book.write(user, None, b.clone()),
            PinWrite::Conflict
        ));
        assert!(matches!(book.read(user), PinRead::Pinned(p) if p == a));
        assert!(matches!(
            book.write(user, Some(a), b.clone()),
            PinWrite::Stored
        ));
        assert!(matches!(book.read(user), PinRead::Pinned(p) if p == b));
    }
}
