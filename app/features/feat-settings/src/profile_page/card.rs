//! The profile card: banner, picture and names with Edit profile, and the
//! editor it opens (J3vb/OwnCord
//! `Client/src/features/settings/AccountProfile.ts`).

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, Window, div, px, size,
};
use owncord_client::types::UserStatus;
use owncord_services::{Spot, banner_picture, moving_picture};
use owncord_ui::theme::parse_hex;
use owncord_ui::{Avatar, Banner, Button, ButtonKind, Key, Text, Theme, UserText};

use super::ProfilePage;
use crate::narrow::narrow;
use crate::pages::section;
use crate::search::sought;
use crate::window::window_size;

/// The banner's height.
const BANNER: f32 = 100.;
/// The picture's width.
const PICTURE: f32 = 80.;
/// The menu beside the page, while there is room for it.
const MENU: f32 = 224.;
/// The window's, page's and card's edges beside the banner.
const EDGES: f32 = 40.;
/// The labels of the folded fields: a search for one unfolds them.
const FIELDS: [Key; 6] = [
    Key::ProfileDisplayName,
    Key::ProfileAbout,
    Key::PictureChange,
    Key::PictureChangeBanner,
    Key::ProfileBannerColour,
    Key::UsernameLabel,
];

impl ProfilePage {
    /// The Profile section of the user shown as `status`; `username_row`
    /// ends the open editor while signed in.
    pub(crate) fn section(
        &self,
        status: UserStatus,
        username_row: Option<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editor = (self.open || sought(&FIELDS, cx)).then(|| {
            div()
                .px(px(16.))
                .pb(px(8.))
                .flex()
                .flex_col()
                .child(self.fields(window, cx))
                .children(username_row)
        });
        let card = div()
            // Over the section's own edges: the banner fills the card.
            .mx(px(-12.))
            .mt(px(-4.))
            .flex()
            .flex_col()
            .child(self.header(status, window, cx))
            .children(editor)
            .into_any_element();
        section(Key::ProfileHeading, [card], cx)
    }

    /// The banner with the colour being picked, the picture over its edge,
    /// the names and Edit profile.
    fn header(
        &self,
        status: UserStatus,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let own = self.own_row(cx);
        let username = (own.as_ref())
            .map(|(_, _, row)| row.username.to_string())
            .unwrap_or_default();
        let name = (own.as_ref())
            .and_then(|(_, _, row)| row.display_name.as_deref().map(str::to_owned))
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| username.clone());
        let spot = Spot("profile-preview", 0);
        let (picture, banner) = own.map_or((None, None), |(session, _, row)| {
            let avatar = row.avatar.as_ref();
            let banner = row.banner.as_ref();
            (
                avatar.and_then(|a| moving_picture(session, a, spot)),
                banner.and_then(|b| banner_picture(session, b, spot)),
            )
        });
        let color = self.editor.current(cx).banner_color;
        let strip = color.as_deref().and_then(parse_hex).unwrap_or(c.accent);
        let area = owncord_ui::room(window);
        let menu = if narrow(cx) { 0. } else { MENU };
        let width = window_size(f32::from(area.width), f32::from(area.height)).0 - menu - EDGES;

        let names = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .truncate()
                    .text_size(t.text.xl)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(UserText::new(name.clone()).0),
            )
            .child(
                div().text_size(t.text.sm).text_color(c.text_muted).child(
                    Text::new(Key::ProfileHandle)
                        .arg("username", username)
                        .resolve(),
                ),
            );
        let picture = Avatar::new(name, px(PICTURE))
            .picture(picture)
            .status(status, c.bg_secondary);
        div()
            .debug_selector(|| "settings-profile-preview".into())
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_t(t.radius.sm)
            .child(
                div()
                    .w_full()
                    .overflow_hidden()
                    .bg(strip)
                    .child(Banner::new(size(px(width), px(BANNER)), strip, banner)),
            )
            .child(
                div().relative().h(px(PICTURE / 2.)).child(
                    div()
                        .absolute()
                        .top(px(-PICTURE / 2. - 4.))
                        .left(px(12.))
                        .p(px(4.))
                        .rounded_full()
                        .bg(c.bg_secondary)
                        .child(picture),
                ),
            )
            .child(
                div()
                    .px(px(16.))
                    .pt(px(12.))
                    .pb(px(16.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(12.))
                    .child(names)
                    .child(self.edit_toggle(cx)),
            )
    }

    /// Edit profile: the card's one accent button while its fields are folded.
    fn edit_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let kind = match self.open {
            true => ButtonKind::Secondary,
            false => ButtonKind::Primary,
        };
        let me = cx.entity().downgrade();
        let edit = Button::new(
            "profile-edit-toggle",
            kind,
            Text::new(Key::SettingsEditProfile),
        )
        .on_click(move |window, cx| {
            me.update(cx, |p, cx| match p.open {
                true => {
                    p.close_editor();
                    cx.notify();
                }
                false => p.open_editor(window, cx),
            })
            .ok();
        });
        let edit = div().child(edit);
        edit.debug_selector(|| "profile-edit-toggle".into())
    }
}
