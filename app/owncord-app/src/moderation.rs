//! What moderation asks of the client: reporting, and what a moderator does
//! from a person's menu.

use std::rc::Rc;
use std::sync::Arc;

use feat_moderation::{MemberActions, ReportDialog, StandingActions};
use gpui::{App, Entity, Task, WeakEntity, Window};
use owncord_bridge::spawn_tokio;
use owncord_client::ClientHandle;
use owncord_client::account::BoxFuture;
use owncord_client::member_actions::MemberApi;
use owncord_client::standing::StandingApi;
use owncord_client::types::{MessageRow, SessionId};
use owncord_services::Person;
use owncord_ui::{MenuItem, OverlayHost};
use owncord_viewmodel::ViewModels;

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

impl MemberActions for ClientModeration {
    fn members(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn MemberApi>> {
        Some(Arc::new(self.0.moderation(session)?))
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

/// What the user may do about `person`; the windows open on `overlay`.
pub(crate) fn member_items(
    client: &ClientHandle,
    models: &WeakEntity<ViewModels>,
    overlay: &Entity<OverlayHost>,
    person: Person,
    cx: &App,
) -> Vec<MenuItem> {
    let Some(m) = models.upgrade() else {
        return Vec::new();
    };
    let actions: Rc<dyn MemberActions> = Rc::new(ClientModeration(client.clone()));
    let who = (person.session, person.user);
    feat_moderation::member_items(m.read(cx), &actions, overlay, who, cx)
}

/// The roles the user may give `person` or take from them.
pub(crate) fn role_items(
    client: &ClientHandle,
    models: &WeakEntity<ViewModels>,
    person: Person,
    cx: &App,
) -> Vec<MenuItem> {
    let Some(m) = models.upgrade() else {
        return Vec::new();
    };
    let actions: Rc<dyn MemberActions> = Rc::new(ClientModeration(client.clone()));
    feat_moderation::role_items(m.read(cx), &actions, (person.session, person.user), cx)
}
