//! What lies over a KLIPY GIF in a message, as in the current client
//! (J3vb/OwnCord `Client/src/features/messaging/message-list/gifFavoriteStar.ts`):
//! KLIPY's mark, and the star that saves the GIF. The star shows under the
//! pointer, and always once the GIF is saved.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::gifs::Gif;
use owncord_client::types::SessionId;
use owncord_services::GifDesk;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, KlipyMark, Text, Theme, over_picture_button};

/// The hover group of the picture at `(row, ix)`.
pub(super) fn group((row, ix): (usize, usize)) -> SharedString {
    format!("external-{row}-{ix}").into()
}

/// KLIPY's mark. It stands at the right, clear of the pause button.
pub(super) fn mark((row, ix): (usize, usize)) -> AnyElement {
    div()
        .debug_selector(move || format!("klipy-mark-{row}-{ix}"))
        .absolute()
        .right(px(6.))
        .bottom(px(6.))
        .opacity(0.9)
        .child(KlipyMark::new(px(18.)))
        .into_any_element()
}

/// The star of the GIF at `url`; `None` on a server that saves none.
pub(super) fn star(
    session: SessionId,
    at: (usize, usize),
    url: &Arc<str>,
    cx: &mut App,
) -> Option<AnyElement> {
    GifDesk::read_saved_once(session, cx);
    let on = GifDesk::star(session, url, cx)?;
    let gif = Gif::new(url, url, "")?;
    let c = Theme::of(cx).colors;
    let (row, ix) = at;
    let (label, glyph, state) = if on {
        (Key::GifUnfavorite, IconName::StarFill, "on")
    } else {
        (Key::GifFavorite, IconName::Star, "off")
    };
    let id = ElementId::NamedInteger(format!("message-gif-star-{ix}").into(), row as u64);
    Some(
        over_picture_button(div().id(id), cx)
            .debug_selector(move || format!("message-gif-star-{row}-{ix}-{state}"))
            .absolute()
            .top(px(6.))
            .right(px(6.))
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .when(on, |d| d.text_color(c.yellow))
            .when(!on, |d| {
                d.opacity(0.)
                    .group_hover(group(at), |d| d.opacity(1.))
                    .focus_visible(|d| d.opacity(1.))
            })
            .tooltip(tooltip(Text::new(label).resolve()))
            // The focus stays in the message box, as for the picture.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                GifDesk::toggle(session, gif.clone(), cx);
            })
            .child(icon(glyph).size(px(16.)))
            .into_any_element(),
    )
}
