//! The profile's picture and banner, each with its buttons.

use gpui::{
    Context, FontWeight, IntoElement, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::PicturePlace;
use owncord_ui::{Key, Text, Theme};

use super::ProfilePage;
use crate::narrow::narrow;
use crate::search::marked;

impl ProfilePage {
    pub(super) fn picture_rows(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (has_picture, has_banner) = self.own_row(cx).map_or((false, false), |(_, _, row)| {
            (row.avatar.is_some(), row.banner.is_some())
        });
        let pictures = [
            (
                Key::UploadsAvatar,
                self.picture_buttons(
                    "settings-avatar",
                    PicturePlace::Avatar,
                    (Key::PictureChange, has_picture),
                    cx,
                ),
            ),
            (
                Key::PictureBanner,
                self.picture_buttons(
                    "settings-banner-picture",
                    PicturePlace::Banner,
                    (Key::PictureChangeBanner, has_banner),
                    cx,
                ),
            ),
        ];
        // Beside each other where the fields have the whole page.
        div()
            .flex()
            .map(|d| {
                if narrow(cx) {
                    d.flex_wrap().gap_x(px(26.)).gap_y(px(14.))
                } else {
                    d.flex_col().gap(px(14.))
                }
            })
            .children(pictures.map(|(label, buttons)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(marked(Text::new(label).resolve(), cx)),
                    )
                    .child(buttons)
            }))
    }
}
