//! The download button of a file, on its card, a voice message, a video's
//! poster and in the picture viewer.

use std::sync::Arc;

use gpui::{App, Div, ElementId, InteractiveElement as _, ParentElement as _, div};
use owncord_client::types::SessionId;
use owncord_services::downloads::{Download, Downloads};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, Text};

/// A file's download button. While the file downloads it stops that
/// instead (D-691); a fetch that cannot be stopped only spins.
pub(crate) fn download_button(
    (id, label): (impl Into<ElementId>, Key),
    (session, file): (SessionId, &str),
    state: Option<&Download>,
    save: impl Fn(&mut App) + 'static,
) -> Div {
    let file: Arc<str> = Arc::from(file);
    let stoppable = matches!(state, Some(Download::Running { task: Some(_), .. }));
    let button = if stoppable {
        let file = Arc::clone(&file);
        Button::icon(id, IconName::X, Text::new(Key::DownloadStop))
            .on_click(move |_, cx| Downloads::cancel(session, &file, cx))
    } else {
        Button::icon(id, IconName::Download, Text::new(label))
            .loading(matches!(state, Some(Download::Running { .. })))
            .on_click(move |_, cx| save(cx))
    };
    let mark = if stoppable { "stop" } else { "save" };
    div()
        .debug_selector(move || format!("download-{mark}-{file}"))
        .child(button)
}
