//! The client's call status, followed into the view models and the logs.

use std::sync::Arc;

use gpui::{App, Entity, Task};
use owncord_bridge::follow;
use owncord_client::ClientHandle;
use owncord_client::event_log::{CallPhase, Event, EventLog};
use owncord_client::types::CallStatus;
use owncord_viewmodel::ViewModels;

/// Writes the call's changes into the logs.
struct CallNotes {
    events: Arc<EventLog>,
    last: CallPhase,
}

impl CallNotes {
    fn note(&mut self, status: &CallStatus) {
        let phase = CallPhase::now(status);
        if std::mem::replace(&mut self.last, phase) != phase {
            tracing::info!(?phase, "call");
            self.events.record(Event::Call { phase });
        }
    }
}

/// Follows the client's call status into the view models (the voice
/// panel and the user's own speaking ring) until the client stops or the
/// returned task is dropped.
pub(crate) fn watch_call(
    client: &ClientHandle,
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> Task<()> {
    let mut rx = client.call_status();
    let mut noted = CallNotes {
        events: client.event_log(),
        last: CallPhase::Left,
    };
    let models = models.downgrade();
    let mut show = move |status: CallStatus, cx: &mut App| {
        noted.note(&status);
        let now = std::time::Instant::now();
        (models.update(cx, |m, cx| m.set_call_status(status, now, cx))).ok();
    };
    let now = rx.borrow_and_update().clone();
    show(now, cx);
    follow(rx, cx, show)
}
