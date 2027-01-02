//! A sticker message's body: the image alone in a 160 px box, or a grey
//! "Deleted sticker" line once the server no longer has it. Sizes and words
//! follow OwnCord `Client/src/features/messaging/message-list/sticker.ts`.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, img, px,
};
use owncord_client::images::{ImageFailure, ImageSource, ImageState};
use owncord_client::types::{MessageSticker, SessionId};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme, UserText};

use super::gif;
use super::pictures::unavailable;
use owncord_services::Pictures;

const SIDE: f32 = 160.;

/// The body of the sticker message `owner` in row `row`.
pub(crate) fn body(
    session: SessionId,
    row: usize,
    sticker: &MessageSticker,
    owner: &str,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Some(id) = sticker.id else {
        return deleted(row, &sticker.name, cx);
    };
    let side = (SIDE * window.scale_factor()).ceil().clamp(1., 4096.) as u32;
    let colors = Theme::of(cx).colors;
    let place = div().size(px(SIDE)).mt(px(2.));
    let source = ImageSource::sticker(id);
    let playable = Pictures::animation(session, source.clone(), (side, side), cx);
    let gif = gif::player(playable, owner, gif::Place::Sticker, window, cx);
    let shown = match Pictures::get(session, source.clone(), (side, side), cx) {
        // Learned after the row was laid out: the line stays in the box
        // reserved for the image, so the list keeps the row's height.
        ImageState::Failed(ImageFailure::Missing) => {
            return place
                .w_full()
                .child(deleted(row, &sticker.name, cx))
                .into_any_element();
        }
        ImageState::Failed(_) => {
            return unavailable(
                place,
                ElementId::NamedInteger("retry-sticker".into(), row as u64),
                move |cx| Pictures::retry(session, source.clone(), (side, side), cx),
                cx,
            );
        }
        ImageState::Ready(image) => {
            let frame = gif.as_ref().and_then(|g| g.read(cx).frame());
            place
                .relative()
                .child(
                    img(frame.unwrap_or(image))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .children(
                    gif.iter()
                        .flat_map(|g| gif::overlay(g, &format!("sticker-{row}"), cx)),
                )
        }
        ImageState::Loading => place
            .flex()
            .items_center()
            .justify_center()
            .rounded(Theme::of(cx).radius.md)
            .bg(colors.bg_tertiary)
            .child(
                icon(IconName::Image)
                    .size(px(24.))
                    .text_color(colors.text_micro),
            ),
    };
    shown
        .id(ElementId::NamedInteger("sticker".into(), row as u64))
        .debug_selector(move || format!("sticker-{row}"))
        .tooltip(tooltip(UserText::new(sticker.name.clone()).0))
        .when_some(gif, |d, gif| {
            d.on_hover(move |on, _, cx| gif.update(cx, |g, cx| g.set_hovered(*on, cx)))
        })
        .into_any_element()
}

fn deleted(row: usize, name: &str, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    div()
        .flex()
        .child(
            div()
                .debug_selector(move || format!("sticker-deleted-{row}"))
                .mt(px(2.))
                .px(px(10.))
                .py(px(6.))
                .rounded(t.radius.sm)
                .bg(t.colors.bg_tertiary)
                .text_color(t.colors.text_muted)
                .text_size(t.text.sm)
                .italic()
                .child(
                    Text::new(Key::StickerDeleted)
                        .arg("name", UserText::new(name.to_owned()).0)
                        .resolve(),
                ),
        )
        .into_any_element()
}

/// What a quote of a sticker message says: a snippet carries only the
/// server's fallback `[Sticker: name]`, so the name is read back from the
/// quoted `line`. `None` for any other text.
pub(crate) fn quoted(line: &str) -> Option<SharedString> {
    let name = line.strip_prefix("[Sticker: ")?.strip_suffix(']')?;
    (!name.is_empty() && !name.contains('\n')).then(|| {
        Text::new(Key::StickerQuote)
            .arg("name", UserText::new(name.to_owned()).0)
            .resolve()
    })
}

#[cfg(test)]
mod tests {
    use super::quoted;

    #[test]
    fn a_quote_reads_the_name_from_the_fallback() {
        let q = |s| quoted(s).map(|t| t.to_string());
        assert_eq!(q("[Sticker: Wave]").as_deref(), Some("Sticker: Wave"));
        assert_eq!(q("[Sticker: a]b]").as_deref(), Some("Sticker: a]b"));
        for other in [
            "[Sticker: ]",
            "hi [Sticker: Wave]",
            "[Sticker: Wave] hi",
            "",
        ] {
            assert_eq!(q(other), None, "{other}");
        }
    }
}
