//! A video this client does not play (D-703): a black box of its shape with a
//! round play button that opens it in the system's player (D-157), and its
//! name and size.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use owncord_client::downloads::shown_file_name;
use owncord_client::types::{Attachment, SessionId};
use owncord_services::downloads::{Download, Downloads, failure_text};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, UserText, over_picture, over_picture_button};
use owncord_viewmodel::files::size_text;

use super::{Shown, save_button};

/// A video's poster: the play button opens it in the system's player
/// (downloading it into the account's cache first), a button at the top
/// right saves it and shows under the pointer or on focus. `unknown`: this
/// client tried, and does not know its format.
pub(super) fn poster(
    session: SessionId,
    a: &Attachment,
    (row, ix): (usize, usize),
    unknown: bool,
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let state = Downloads::state(session, &a.id, cx);
    let saving = Downloads::saving(session, &a.id, cx);
    let id = |part: &str| ElementId::NamedInteger(format!("video-{part}-{ix}").into(), row as u64);
    let center: AnyElement = match &state {
        Some(d @ Download::Running { .. }) => div()
            .text_size(t.text.sm)
            .child(
                Text::new(if saving {
                    Key::Downloading
                } else {
                    Key::VideoOpening
                })
                .arg("percent", d.percent().unwrap_or(0).to_string())
                .resolve(),
            )
            .into_any_element(),
        _ => icon(IconName::Play).size(px(24.)).into_any_element(),
    };
    let label: SharedString =
        format!("{} · {}", shown_file_name(&a.filename), size_text(a.size)).into();
    let failed = match &state {
        Some(Download::Failed(why)) if saving => Some(failure_text(*why)),
        Some(Download::Failed(_)) => Some(Text::new(Key::VideoFailed)),
        _ => unknown.then(|| Text::new(Key::VideoFormatUnknown)),
    };
    let on_play = a.clone();
    let group: SharedString = format!("video-{row}-{ix}").into();
    super::sized(super::size_of(session, a, cx), cx)
        .group(group.clone())
        .debug_selector(move || format!("video-poster-{row}-{ix}"))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    over_picture_button(div().id(id("play")), cx)
                        .debug_selector(move || format!("video-play-{row}-{ix}"))
                        .h(px(48.))
                        .min_w(px(48.))
                        .px(t.space.s2)
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .tooltip(owncord_ui::kit::tooltip(
                            Text::new(Key::VideoOpen).resolve(),
                        ))
                        .on_click(move |_, _, cx| {
                            Downloads::open(session, &on_play, cx);
                        })
                        .child(center),
                ),
        )
        .child(save_button(session, a, id("save"), Shown::Under(group), cx))
        .child(
            div()
                .absolute()
                .left(px(8.))
                .bottom(px(8.))
                .max_w(relative(0.8))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    over_picture(div(), cx)
                        .debug_selector(move || format!("video-label-{row}-{ix}"))
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(t.radius.sm)
                        .text_size(t.text.xs)
                        .truncate()
                        .text_ellipsis_middle()
                        .child(UserText::new(label).0),
                )
                .when_some(failed, |d, failed| {
                    d.child(
                        over_picture(div(), cx)
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(t.radius.sm)
                            .text_size(t.text.xs)
                            .child(failed.resolve()),
                    )
                }),
        )
        .into_any_element()
}
