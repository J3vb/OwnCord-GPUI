//! What the engine reported, recorded on its way to the client.
//!
//! The client routes engine outputs (state, errors, peer trust) to the
//! orchestrator and drops what it has no view for yet, so the test reads
//! them in between: [`observe`] forwards every output unchanged.

use std::sync::{Arc, Mutex, PoisonError};

use owncord_voice_api::{
    EngineState, VoiceOutput, VoiceOutputKind, VoiceOutputReceiver, output_channel,
};
use tokio::task::JoinHandle;

/// What the engine said about the calls of this process.
#[derive(Debug, Default, Clone)]
pub struct CallLog {
    /// Every engine state, in order, as text.
    pub states: Vec<String>,
    /// Every engine error, in order, as text (`E2ee(..)` is a key error).
    pub errors: Vec<String>,
    /// Every peer standing, in order: `user:trust`.
    pub peers: Vec<String>,
    /// How many times the engine reported `Connected { secured: true }`.
    pub secured_connects: u32,
}

/// The shared log and the forwarder's handle.
#[derive(Debug, Clone)]
pub struct Observed {
    log: Arc<Mutex<CallLog>>,
}

impl Observed {
    /// A copy of the log now.
    pub fn snapshot(&self) -> CallLog {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Forwards `outputs` to the receiver it returns, recording state, error
/// and peer outputs on the way and handing each to `on_event` (a JSON line
/// writer). Frames pass through untouched and unrecorded.
pub fn observe(
    mut outputs: VoiceOutputReceiver,
    on_event: impl Fn(&str, &str) + Send + 'static,
) -> (VoiceOutputReceiver, Observed, JoinHandle<()>) {
    let (tx, rx) = output_channel();
    let log = Arc::new(Mutex::new(CallLog::default()));
    let shared = Arc::clone(&log);
    let task = tokio::spawn(async move {
        while let Some(out) = outputs.recv().await {
            record(&shared, &out, &on_event);
            if tx.send(out).await.is_err() {
                return;
            }
        }
    });
    (rx, Observed { log }, task)
}

fn record(log: &Mutex<CallLog>, out: &VoiceOutput, on_event: &impl Fn(&str, &str)) {
    let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
    match &out.kind {
        VoiceOutputKind::State(state) => {
            if matches!(state, EngineState::Connected { secured: true }) {
                log.secured_connects += 1;
            }
            let text = format!("{state:?}");
            on_event("engine_state", &text);
            log.states.push(text);
        }
        VoiceOutputKind::Error(e) => {
            let text = format!("{e:?}");
            on_event("engine_error", &text);
            log.errors.push(text);
        }
        VoiceOutputKind::Peer(p) => {
            let text = format!("{}:{:?}", p.user.get(), p.trust);
            on_event("peer", &text);
            log.peers.push(text);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::{ChannelId, RequestId, SessionId};
    use owncord_voice_api::{JoinAttempt, VoiceError, VoiceOwner};

    fn out(kind: VoiceOutputKind) -> VoiceOutput {
        VoiceOutput {
            owner: VoiceOwner {
                session_id: SessionId::new(1).unwrap(),
                channel: ChannelId::new(1).unwrap(),
                join_attempt: JoinAttempt(1),
                request_id: RequestId::from_random_bytes([1; 16]),
            },
            kind,
        }
    }

    #[tokio::test]
    async fn outputs_are_recorded_and_forwarded_in_order() {
        let (tx, rx) = output_channel();
        let (mut fwd, seen, _task) = observe(rx, |_, _| {});
        tx.send(out(VoiceOutputKind::State(EngineState::Connecting)))
            .await
            .unwrap();
        tx.send(out(VoiceOutputKind::State(EngineState::Connected {
            secured: true,
        })))
        .await
        .unwrap();
        tx.send(out(VoiceOutputKind::Error(VoiceError::Microphone)))
            .await
            .unwrap();
        for _ in 0..3 {
            assert!(fwd.recv().await.is_some());
        }
        let log = seen.snapshot();
        assert_eq!(log.states.len(), 2);
        assert_eq!(log.secured_connects, 1);
        assert_eq!(log.errors, vec!["Microphone".to_owned()]);
    }
}
