//! Says which server did not take the status the user chose for all of them.

use gpui::{App, Entity};
use owncord_client::types::SessionId;
use owncord_ui::{Key, Text, Toast, ToastKind, UserText};
use owncord_viewmodel::ViewModels;

/// The server of `session` refused it.
pub(crate) fn refused(session: SessionId, models: &Entity<ViewModels>, cx: &mut App) {
    let servers = models.read(cx).servers.clone();
    let Some(name) = (servers.read(cx).entry(session)).map(|e| UserText::new(e.name.to_string()).0)
    else {
        return;
    };
    let text = Text::new(Key::StatusRefused).arg("server", name);
    Toast::new(ToastKind::Warning, text).show(cx);
}
