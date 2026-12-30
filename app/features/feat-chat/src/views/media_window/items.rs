//! One picture or one file of the media panel.

use gpui::{
    Context, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, div, img, px,
};
use owncord_client::channel_media::ChannelMediaItem;
use owncord_client::clips::voice_clip;
use owncord_client::downloads::shown_file_name;
use owncord_client::images::ImageState;
use owncord_client::types::Attachment;
use owncord_services::Pictures;
use owncord_ui::components::label_text;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme, UserText, file_icon};
use owncord_viewmodel::media_layout::{self, Tile};
use owncord_viewmodel::{files, server_date};

use super::super::pictures::decode_box;
use super::MediaWindow;

impl MediaWindow {
    /// A picture, or a box with the name of a video.
    pub(super) fn tile(
        &self,
        item: &ChannelMediaItem,
        scale: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let a = &item.attachment;
        let (file, message) = (a.id.clone(), item.message_id);
        let selector = format!("media-item-{file}");
        let tile = div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector(move || selector.clone())
            .flex_1()
            .min_w_0()
            .h(px(self.tile))
            .rounded(t.radius.sm)
            .overflow_hidden()
            .bg(c.bg_secondary)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(t.space.s1)
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.press(&file, message, cx)));
        if self.covered(item) {
            let word = Text::new(Key::PictureSpoiler).resolve();
            return tile
                .bg(c.bg_active)
                .font_weight(FontWeight::BOLD)
                .text_color(c.header_primary)
                .child(word);
        }
        let name = file_name(a);
        let tile = tile.tooltip(tooltip(name.clone()));
        let named = |glyph: IconName| {
            [
                icon(glyph).size(px(24.)).into_any_element(),
                div()
                    .max_w_full()
                    .px(t.space.s2)
                    .truncate()
                    .text_ellipsis_middle()
                    .child(name.clone())
                    .into_any_element(),
            ]
        };
        if !media_layout::is_picture(a) {
            let glyph = if files::is_video(a) {
                IconName::Play
            } else {
                file_icon(files::kind(a))
            };
            return tile.children(named(glyph));
        }
        let place = Tile {
            x: 0.,
            y: 0.,
            width: self.tile,
            height: self.tile,
        };
        let size = decode_box(a.width.zip(a.height), &place, true, scale);
        let previews = self.models.read(cx).picture_previews(self.session);
        let preview = media_layout::takes_preview(a, previews, size);
        match Pictures::attachment(self.session, &a.id, preview, size, cx) {
            ImageState::Ready(picture) => {
                tile.child(img(picture).size_full().object_fit(ObjectFit::Cover))
            }
            ImageState::Loading => tile.child(icon(IconName::Image).size(px(24.))),
            ImageState::Failed(_) => tile.children(named(IconName::ImageOff)),
        }
    }

    /// One file: its kind, name, size, who posted it and when.
    pub(super) fn file(&self, item: &ChannelMediaItem, cx: &Context<Self>) -> Stateful<Div> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let a = &item.attachment;
        let m = self.models.read(cx);
        let who = self.name_of(item.user.id, cx);
        let who = who.unwrap_or_else(|| label_text(&item.user.username));
        let date = server_date(&item.timestamp, m.times.read(cx), m.tz());
        let meta = facts(a, &who, date.as_deref());
        let (file, message) = (a.id.clone(), item.message_id);
        let selector = format!("media-item-{file}");
        div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector(move || selector.clone())
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(8.))
            .rounded(t.radius.sm)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.press(&file, message, cx)))
            .child(
                div()
                    .flex_none()
                    .size(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(t.radius.sm)
                    .bg(c.bg_secondary)
                    .text_color(c.text_muted)
                    .child(icon(file_icon(files::kind(a))).size(px(18.))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_color(c.text_normal)
                            .child(file_name(a)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(meta),
                    ),
            )
    }
}

/// A file's name as every other place shows it.
pub(super) fn file_name(a: &Attachment) -> SharedString {
    UserText::new(shown_file_name(&a.filename)).0
}

/// The line under a file's name: a voice message's length, the size, who
/// posted it and when.
pub(super) fn facts(a: &Attachment, who: &str, date: Option<&str>) -> String {
    let length = voice_clip(a).map(|clip| files::clip_time(clip.length));
    let size = files::size_text(a.size);
    let parts = [length.as_deref(), Some(&*size), Some(who), date];
    let parts: Vec<&str> = parts.into_iter().flatten().collect();
    parts.join(" \u{b7} ")
}
