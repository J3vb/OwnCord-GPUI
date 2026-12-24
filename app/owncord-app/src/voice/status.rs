//! The client's call status, followed into the view models and the logs.

use std::sync::Arc;

use gpui::{App, Entity};
use owncord_bridge::spawn_tokio;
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
/// panel and the user's own speaking ring) until the client stops.
pub(crate) fn watch_call(client: &ClientHandle, models: &Entity<ViewModels>, cx: &mut App) {
    let mut rx = client.call_status();
    let first = rx.borrow().clone();
    let mut noted = CallNotes {
        events: client.event_log(),
        last: CallPhase::Left,
    };
    noted.note(&first);
    models.update(cx, |m, cx| {
        m.set_call_status(first, std::time::Instant::now(), cx);
    });
    let models = models.downgrade();
    cx.spawn(async move |cx| {
        loop {
            let next = cx.update(|cx| {
                spawn_tokio(cx, async move {
                    let open = rx.changed().await.is_ok();
                    let status: CallStatus = rx.borrow_and_update().clone();
                    (rx, open, status)
                })
            });
            let Ok((back, open, status)) = next.await else {
                return;
            };
            rx = back;
            noted.note(&status);
            let Some(models) = models.upgrade() else {
                return;
            };
            models.update(cx, |m, cx| {
                m.set_call_status(status, std::time::Instant::now(), cx);
            });
            if !open {
                return;
            }
        }
    })
    .detach();
}
