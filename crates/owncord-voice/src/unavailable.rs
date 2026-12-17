//! An engine with no media, for tests above the voice crate that need a
//! real `VoiceEngine` but no LiveKit (the app runs `LiveKitEngine`).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use owncord_voice_api::{
    DeviceInfo, EngineBusy, VoiceDirective, VoiceEngine, VoiceOutputReceiver, VoiceOutputSender,
    output_channel,
};

/// A voice engine with no media: it accepts directives and does nothing.
#[derive(Debug)]
pub struct UnavailableEngine {
    // Held so the client's output loop stays open until shutdown.
    _outputs: VoiceOutputSender,
}

impl UnavailableEngine {
    /// The engine and its output stream, for `Client::start`.
    pub fn start() -> (Arc<dyn VoiceEngine>, VoiceOutputReceiver) {
        let (tx, rx) = output_channel();
        (Arc::new(Self { _outputs: tx }), rx)
    }
}

impl VoiceEngine for UnavailableEngine {
    fn submit(&self, directive: VoiceDirective) -> Result<(), EngineBusy> {
        drop(directive);
        Ok(())
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        Vec::new()
    }

    fn close(&self) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        Box::pin(async {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_is_ready_at_once_and_repeatable() {
        let (engine, _outputs) = UnavailableEngine::start();
        assert!(engine.devices().is_empty());
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        for _ in 0..2 {
            assert!(engine.close().as_mut().poll(&mut cx).is_ready());
        }
    }
}
