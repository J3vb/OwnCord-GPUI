//! A message's files (UI-19): a 420 px card per file with its type icon,
//! the name (a click saves it), the size and a download button.

use std::sync::Arc;

use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::downloads::clean_file_name;
use owncord_client::types::{Attachment, SessionId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, Key, Text, Theme, UserText};
use owncord_viewmodel::files::{FileKind, kind, size_text};
use owncord_viewmodel::media_layout::{self, MAX_WIDTH};

use crate::downloads::{Download, Downloads};

/// The file cards of a row, or `None` when it has only pictures or none.
pub(crate) fn cards(
    session: SessionId,
    row: usize,
    attachments: &Arc<[Attachment]>,
    cx: &mut App,
) -> Option<AnyElement> {
    let files: Vec<&Attachment> = attachments
        .iter()
        .filter(|a| !media_layout::is_picture(a))
        .collect();
    if files.is_empty() {
        return None;
    }
    let mut out = div().flex().flex_col().gap(px(4.)).mt(px(4.));
    for (ix, a) in files.into_iter().enumerate() {
        out = out.child(card(session, a, (row, ix), cx));
    }
    Some(out.into_any_element())
}

fn kind_icon(k: FileKind) -> IconName {
    match k {
        FileKind::Archive => IconName::FileArchive,
        FileKind::Document => IconName::FileText,
        FileKind::Audio => IconName::Headphones,
        FileKind::Video => IconName::FileVideoCamera,
        FileKind::Image => IconName::FileImage,
        FileKind::Code => IconName::FileCode,
        FileKind::Other => IconName::File,
    }
}

fn card(session: SessionId, a: &Attachment, (row, ix): (usize, usize), cx: &mut App) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let state = Downloads::state(session, &a.id, cx);
    let detail: SharedString = match &state {
        Some(d @ Download::Running { .. }) => Text::new(Key::Downloading)
            .arg("percent", d.percent().unwrap_or(0).to_string())
            .resolve(),
        Some(Download::Failed) => Text::new(Key::DownloadFailed).resolve(),
        None => size_text(a.size).into(),
    };
    let failed = matches!(state, Some(Download::Failed));
    let running = matches!(state, Some(Download::Running { .. }));
    let id = |part: &str| ElementId::NamedInteger(format!("file-{part}-{ix}").into(), row as u64);
    let on_name = a.clone();
    let on_button = a.clone();
    div()
        .debug_selector(move || format!("file-card-{row}-{ix}"))
        .w_full()
        .max_w(px(MAX_WIDTH))
        .flex()
        .items_center()
        .gap(t.space.s3)
        .px(t.space.s3)
        .py(px(10.))
        .bg(c.bg_secondary)
        .border_1()
        .border_color(c.border)
        .rounded(t.radius.md)
        .child(
            icon(kind_icon(kind(a)))
                .size(px(28.))
                .text_color(c.text_link),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id(id("name"))
                        .debug_selector(move || format!("file-name-{row}-{ix}"))
                        .truncate()
                        .text_color(c.text_link)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .tooltip(owncord_ui::kit::tooltip(Text::new(Key::Download).resolve()))
                        .on_click(move |_, _, cx| Downloads::save(session, &on_name, cx))
                        .child(UserText::new(clean_file_name(&a.filename)).0),
                )
                .child(
                    div()
                        .text_size(t.text.xs)
                        .text_color(if failed { c.text_danger } else { c.text_muted })
                        .child(detail),
                ),
        )
        .child(
            Button::icon(id("download"), IconName::Download, Text::new(Key::Download))
                .loading(running)
                .on_click(move |_, cx| Downloads::save(session, &on_button, cx)),
        )
        .into_any_element()
}
