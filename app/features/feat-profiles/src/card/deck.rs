//! The card beside what was pressed: a head with the picture, the names and
//! the status, then the custom status, the rows, the song, about me, the note
//! and the actions.
//!
//! The look follows J3vb/OwnCord (AGPL-3.0):
//! `Client/src/styles/app/deck-profile.css`.

use gpui::{
    App, Div, FontWeight, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_services::{Spot, moving_picture};
use owncord_ui::components::{status_color, status_label};
use owncord_ui::kit::tooltip;
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Avatar, Key, Text, UserText, streamer};
use owncord_viewmodel::{Member, MemberList};

use super::ProfileCard;
use super::rows::eyebrow;
use super::song::song;

const PICTURE: f32 = 48.;

impl ProfileCard {
    pub(super) fn deck(
        &self,
        member: &Member,
        list: &MemberList,
        t: &ThemeTokens,
        cx: &App,
    ) -> Div {
        let c = t.colors;
        let about = (member.row.about.as_deref()).filter(|s| !s.trim().is_empty());
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .pb(px(12.))
            .child(self.head(member, t))
            .children(self.custom_status(member, t, cx))
            .child(self.rows(member, list, t, cx))
            .children(song(member, false, t, cx).map(|song| song.mx(px(14.))))
            .children(about.map(|about| {
                div()
                    .debug_selector(|| "profile-about".into())
                    .mx(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(eyebrow(Key::PersonAbout, t).text_color(c.text_faint))
                    .child(div().child(streamer::written(about, cx)))
            }))
            .children(self.note.clone().map(|note| {
                div()
                    .mx(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(eyebrow(Key::PersonNoteMine, t))
                    .child(note)
            }))
            .children(self.actions(t, cx))
    }

    fn head(&self, member: &Member, t: &ThemeTokens) -> Div {
        let c = t.colors;
        let spot = Spot("profile", member.user.get());
        let picture = (member.row.avatar.as_deref())
            .and_then(|a| moving_picture(self.person.session, a, spot));
        let status = member.status();
        let word = Text::new(status_label(status)).resolve();
        let username = UserText::new(member.row.username.to_string()).0;
        let handle = Text::new(Key::ProfileHandle).arg("username", username);
        let pill = div()
            .debug_selector(|| "profile-status".into())
            .mt(px(4.))
            .px(px(6.))
            .py(px(1.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border_strong)
            .text_size(t.text.xxs)
            .font_weight(FontWeight::BOLD)
            .child(
                div()
                    .flex_none()
                    .size(px(6.))
                    .rounded_full()
                    .bg(status_color(status, &c)),
            )
            .child(word.to_uppercase());
        div()
            .flex()
            .gap(px(12.))
            .px(px(14.))
            .pt(px(14.))
            .pb(px(12.))
            .border_b_1()
            .border_color(c.border)
            .child(
                div()
                    .id("profile-picture")
                    .debug_selector(|| "profile-picture".into())
                    .flex_none()
                    .tooltip(tooltip(word))
                    .child(
                        Avatar::new(member.name.to_string(), px(PICTURE))
                            .picture(picture)
                            .status(status, c.bg_secondary)
                            .phone(member.presence.mobile),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(2.))
                    .min_w_0()
                    .child(
                        div()
                            .debug_selector(|| "profile-name".into())
                            .max_w_full()
                            .truncate()
                            .text_size(t.text.lg)
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(UserText::new(member.name.to_string()).0),
                    )
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .text_color(c.text_muted)
                            .child(handle.resolve()),
                    )
                    .child(pill),
            )
    }

    fn custom_status(&self, member: &Member, t: &ThemeTokens, cx: &App) -> Option<Div> {
        let c = t.colors;
        let status = (member.presence.custom_status.as_deref()).filter(|s| !s.trim().is_empty())?;
        let clears = self.clears(member, cx).map(|clears| {
            div()
                .debug_selector(|| "profile-status-clears".into())
                .flex_none()
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(clears)
        });
        Some(
            div()
                .debug_selector(|| "profile-custom-status".into())
                .mx(px(14.))
                .px(px(9.))
                .py(px(7.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(t.radius.sm)
                .border_1()
                .border_color(c.border)
                .bg(c.bg_tertiary)
                .child(div().flex_1().min_w_0().child(streamer::line(status, cx).0))
                .children(clears),
        )
    }
}
