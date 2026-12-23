//! What moderation asks of the client: for now, reporting.

use std::rc::Rc;
use std::sync::Arc;

use feat_moderation::{ReportDialog, StandingActions};
use gpui::{App, Entity, Task, Window};
use owncord_bridge::spawn_tokio;
use owncord_client::ClientHandle;
use owncord_client::account::BoxFuture;
use owncord_client::standing::StandingApi;
use owncord_client::types::{MessageRow, SessionId};
use owncord_ui::OverlayHost;

/// The client behind the moderation screens.
struct ClientModeration(ClientHandle);

impl StandingActions for ClientModeration {
    fn standing(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn StandingApi>> {
        Some(Arc::new(self.0.moderation(session)?))
    }

    fn run(&self, work: BoxFuture<'static, ()>, cx: &mut App) -> Task<()> {
        let task = spawn_tokio(cx, work);
        cx.background_executor().spawn(async move {
            // A runtime that is gone leaves the work without an answer.
            let _ = task.await;
        })
    }
}

/// Opens the window on `overlay` that reports `row` or one of its files.
pub(crate) fn report_message(
    client: &ClientHandle,
    overlay: &Entity<OverlayHost>,
    session: SessionId,
    row: &MessageRow,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(message) = row.server_id() else {
        return;
    };
    let actions = Rc::new(ClientModeration(client.clone()));
    let files = row.attachments.iter();
    let files = files.map(|a| (a.id.to_string(), a.filename.to_string()));
    ReportDialog::message(
        overlay,
        actions,
        session,
        message,
        files.collect(),
        window,
        cx,
    );
}
