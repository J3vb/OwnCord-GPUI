//! `FakeVoiceEngine`: records directives and emits scripted outputs, for
//! client, view-model, UI and feature tests (section 2.4: no test outside
//! `owncord-voice` links libwebrtc).

use crate::engine::{EngineBusy, OutputClosed, VoiceEngine, VoiceOutputSender};
use crate::types::{
    CallSecurity, DeviceInfo, IdentitySecret, PinBook, PinRead, VoiceDirective, VoiceOutput,
};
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
    busy: AtomicBool,
    closes: AtomicUsize,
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

    fn write(&self, user: UserId, pins: Arc<str>) -> bool {
        if self.broken.load(Ordering::Relaxed) {
            return false;
        }
        self.pins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(user, pins);
        true
    }
}

/// A [`CallSecurity`] for tests of code that never parses the key (the fake
/// engine): the identity bytes are not a real key.
pub fn test_security(me: UserId) -> CallSecurity {
    CallSecurity {
        me,
        identity: IdentitySecret(Arc::new(SecretSlice::from(vec![0u8; 8]))),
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
    use crate::engine::output_channel;
    use crate::types::{DeviceSelection, EngineState, JoinAttempt, VoiceOutputKind, VoiceOwner};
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
}
