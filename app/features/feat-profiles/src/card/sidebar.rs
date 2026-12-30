//! The column beside a direct message: banner, a large picture, the names,
//! the status and what they do, about me, when they joined, the note, and
//! Report and Block.
//!
//! The look follows J3vb/OwnCord (AGPL-3.0):
//! `Client/src/styles/app/dm-profile-sidebar.css`.

use gpui::{
    App, Div, FontWeight, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px, size,
};
use owncord_services::{Spot, banner_picture, moving_picture};
use owncord_ui::components::{status_color, status_label};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::theme::{ThemeTokens, parse_hex};
use owncord_ui::{Avatar, Banner, Key, Text, UserText, streamer};
use owncord_viewmodel::{Member, now_unix_ms};

use super::rows::{eyebrow, playing_for};
use super::song::song;
use super::{PANEL_WIDTH, ProfileCard};

const PICTURE: f32 = 80.;
/// The picture's edge, in the column's colour.
const RIM: f32 = 4.;
const BANNER: f32 = 60.;

impl ProfileCard {
    pub(super) fn sidebar(&self, member: &Member, t: &ThemeTokens, cx: &App) -> Div {
        let c = t.colors;
        let about = (member.row.about.as_deref()).filter(|s| !s.trim().is_empty());
        let centred = || div().flex().justify_center().text_color(c.text_muted);
        let name = UserText::new(member.name.to_string()).0;
        let username = UserText::new(member.row.username.to_string()).0;
        let handle = (member.name != member.row.username).then(|| {
            let line = Text::new(Key::ProfileHandle).arg("username", username);
            centred().child(line.resolve())
        });
        let custom = (member.presence.custom_status.as_deref())
            .filter(|s| !s.trim().is_empty())
            .map(|s| {
                centred()
                    .debug_selector(|| "profile-custom-status".into())
                    .child(streamer::line(s, cx).0)
            });
        div()
            .flex()
            .flex_col()
            .child(self.face(member, t))
            .child(
                div()
                    .px(px(16.))
                    .pb(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .debug_selector(|| "profile-name".into())
                            .flex()
                            .justify_center()
                            .text_size(t.text.xl)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(div().truncate().child(name)),
                    )
                    .children(handle)
                    .children(custom)
                    .child(status(member, t))
                    .children(playing(member, t, cx))
                    .children(song(member, true, t, cx).map(|song| song.mt(px(8.)).text_center()))
                    .children(about.map(|about| {
                        section(t)
                            .debug_selector(|| "profile-about".into())
                            .child(eyebrow(Key::PersonAbout, t).text_size(t.text.xs).mb(px(8.)))
                            .child(
                                div()
                                    .text_size(t.text.md)
                                    .child(streamer::written(about, cx)),
                            )
                    }))
                    .children(self.joined(member, cx).map(|joined| {
                        section(t)
                            .debug_selector(|| "profile-joined".into())
                            .child(
                                eyebrow(Key::PersonMemberSince, t)
                                    .text_size(t.text.xs)
                                    .mb(px(8.)),
                            )
                            .child(
                                div()
                                    .text_size(t.text.md)
                                    .child(SharedString::from(joined.date)),
                            )
                    }))
                    .children(self.note.clone().map(|note| {
                        section(t)
                            .child(eyebrow(Key::PersonNote, t).text_size(t.text.xs).mb(px(8.)))
                            .child(note)
                    }))
                    .child(section(t).child(self.panel_actions(t, cx))),
            )
    }

    /// The banner, when they have one, and the picture over its edge.
    fn face(&self, member: &Member, t: &ThemeTokens) -> Div {
        let c = t.colors;
        let (session, row) = (self.person.session, &member.row);
        let spot = Spot("profile", member.user.get());
        let banner = (row.banner.as_deref()).and_then(|b| banner_picture(session, b, spot));
        let color = row.banner_color.as_deref().and_then(parse_hex);
        let strip = (banner.is_some() || color.is_some()).then(|| {
            let size = size(PANEL_WIDTH - px(2.), px(BANNER));
            Banner::new(size, color.unwrap_or(c.accent), banner)
        });
        let picture = (row.avatar.as_deref()).and_then(|a| moving_picture(session, a, spot));
        let top = if strip.is_some() { -40. } else { 24. };
        let word = Text::new(status_label(member.status())).resolve();
        div()
            .flex()
            .flex_col()
            .children(strip)
            .child(
                div().flex().justify_center().mt(px(top)).mb(px(12.)).child(
                    div()
                        .id("profile-picture")
                        .debug_selector(|| "profile-picture".into())
                        .p(px(RIM))
                        .rounded_full()
                        .bg(c.bg_secondary)
                        .tooltip(tooltip(word))
                        .child(
                            Avatar::new(member.name.to_string(), px(PICTURE))
                                .picture(picture)
                                .status(member.status(), c.bg_secondary)
                                .dot(px(16.))
                                .phone(member.presence.mobile),
                        ),
                ),
            )
    }
}

/// A part under its own line.
fn section(t: &ThemeTokens) -> Div {
    div()
        .mt(px(8.))
        .pt(px(12.))
        .border_t_1()
        .border_color(t.colors.border)
}

/// The status in words, with its dot.
fn status(member: &Member, t: &ThemeTokens) -> Div {
    let status = member.status();
    div()
        .debug_selector(|| "profile-status".into())
        .flex()
        .justify_center()
        .items_center()
        .gap(px(6.))
        .text_color(t.colors.text_muted)
        .child(
            div()
                .flex_none()
                .size(px(8.))
                .rounded_full()
                .bg(status_color(status, &t.colors)),
        )
        .child(Text::new(status_label(status)).resolve())
}

/// "Playing Chess · for 23 min", under the status.
fn playing(member: &Member, t: &ThemeTokens, cx: &App) -> Option<Div> {
    let game = member.presence.activity.as_ref()?;
    let name = streamer::line(&game.name, cx).0;
    let line = Text::new(Key::PersonPlayingGame).arg("game", name).resolve();
    let since = playing_for(game.started_at_ms, now_unix_ms()).resolve();
    Some(
        div()
            .debug_selector(|| "profile-playing".into())
            .flex()
            .justify_center()
            .items_center()
            .gap(px(4.))
            .text_color(t.colors.text_muted)
            .child(icon(IconName::Gamepad2).size(px(14.)).flex_none())
            .child(div().truncate().child(format!("{line} \u{00B7} {since}"))),
    )
}
