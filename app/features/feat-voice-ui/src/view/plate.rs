//! What lies over the picture of a tile: whose it is, what their microphone
//! does, and the dark ground of it all.
//!
//! The looks are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/video.css` and `deck-stage.css`.

use gpui::{
    App, FontWeight, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::components::live_badge;
use owncord_ui::kit::{IconName, icon, scrim, scrim_strong};
use owncord_ui::{Key, Text, Theme, UserText};
use owncord_viewmodel::CallPerson;

use super::tile::Seat;

/// The height of the bar with the name along the foot of the stage.
pub(super) const STAGE_PLATE: f32 = 34.;

/// The person's name in a line of words, "You" for the user.
pub(crate) fn shown_name(person: Option<&CallPerson>) -> SharedString {
    if person.is_some_and(|p| p.me) {
        return Text::new(Key::CallYou).resolve();
    }
    person_name(person)
}

/// The person's name, also that of the user, as their own tile shows it.
pub(super) fn person_name(person: Option<&CallPerson>) -> SharedString {
    match person {
        Some(p) if !p.name.is_empty() => UserText::new(p.name.to_string()).0,
        Some(p) if p.me => Text::new(Key::CallYou).resolve(),
        _ => Text::new(Key::VoiceUnknownMember).resolve(),
    }
}

/// The words on a camera or a `screen`. After J3vb/OwnCord (AGPL-3.0)
/// `Client/src/pages/main-page/pageShared.ts` (`tileLabel`).
fn video_name(person: Option<&CallPerson>, screen: bool) -> SharedString {
    let name = person_name(person);
    let words = if screen {
        Key::CallTileScreen
    } else if person.is_some_and(|p| p.me && !p.name.is_empty()) {
        Key::CallTileYou
    } else {
        return name;
    };
    Text::new(words).arg("name", name).resolve()
}

/// The name in the tile's `seat`, with LIVE on a `screen` that is shared now:
/// over its foot on the stage, in a corner of the full screen, else on a small
/// plate.
pub(super) fn name_plate(
    person: Option<&CallPerson>,
    (screen, live): (bool, bool),
    seat: Seat,
    cx: &App,
) -> gpui::Div {
    let t = Theme::of(cx);
    let plate = div()
        .debug_selector(|| "tile-name".into())
        .absolute()
        .flex()
        .items_center()
        .text_color(gpui::white())
        .font_weight(FontWeight::SEMIBOLD);
    let name = div().min_w_0().truncate().child(video_name(person, screen));
    match seat {
        Seat::Stage => plate
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(STAGE_PLATE))
            .px(px(10.))
            .gap(px(8.))
            .bg(scrim_strong())
            .text_size(t.text.sm),
        Seat::Full => plate
            .left(px(8.))
            .top(px(12.))
            .max_w(gpui::relative(0.5))
            .gap(px(6.))
            .text_size(t.text.sm),
        Seat::Grid | Seat::Row => plate
            .left(px(6.))
            .right(px(6.))
            .bottom(px(6.))
            .h(px(20.))
            .px(px(6.))
            .gap(px(6.))
            .rounded(t.radius.sm)
            .bg(scrim_strong())
            .text_size(t.text.xs),
    }
    .child(if seat == Seat::Full {
        name.px(px(6.)).py(px(2.)).rounded(t.radius.sm).bg(scrim())
    } else {
        name
    })
    .when(live, |d| d.child(live_badge(cx)))
}

/// Who shares a screen, on a dark square of the mini player, while it is
/// `live`.
pub(crate) fn screen_plate(name: SharedString, live: bool, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .absolute()
        .max_w(gpui::relative(0.9))
        .h(px(22.))
        .px(px(7.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(t.radius.sm)
        .bg(scrim())
        .text_size(t.text.sm)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(gpui::white())
        .child(div().min_w_0().truncate().child(name))
        .when(live, |d| d.child(live_badge(cx)))
}

/// The crossed-out microphone or headphones of somebody whose sound is off,
/// `low` px over the foot of their tile.
pub(super) fn sound_badge(person: Option<&CallPerson>, low: f32, cx: &App) -> Option<gpui::Div> {
    let person = person?;
    let (name, glyph, ink) = if person.deafened {
        let red = Theme::of(cx).colors.text_danger;
        ("tile-deafened", IconName::HeadphoneOff, red)
    } else if person.muted {
        ("tile-muted", IconName::MicOff, gpui::white())
    } else {
        return None;
    };
    Some(
        dark(cx)
            .debug_selector(|| name.into())
            .absolute()
            .right(px(8.))
            .bottom(px(low))
            .p(px(3.))
            .text_color(ink)
            .child(icon(glyph).size(px(14.))),
    )
}

/// CAM, at the top left of a camera.
pub(super) fn cam_mark(cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .debug_selector(|| "tile-cam".into())
        .absolute()
        .top(px(6.))
        .left(px(6.))
        .px(px(4.))
        .rounded(t.radius.sm)
        .bg(scrim_strong())
        .text_size(t.text.xxs)
        .line_height(px(15.))
        .font_weight(FontWeight::EXTRA_BOLD)
        .text_color(gpui::white())
        .child(Text::new(Key::CallCam).resolve())
}

/// The words over a tile without a picture.
pub(crate) fn tile_line(text: SharedString, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .absolute()
        .inset_0()
        .p(t.space.s4)
        .flex()
        .items_center()
        .justify_center()
        .text_center()
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        .child(text)
}

/// The dark square under what lies over a picture.
pub(crate) fn dark(cx: &App) -> gpui::Div {
    div()
        .flex_none()
        .rounded(Theme::of(cx).radius.sm)
        .bg(scrim())
        .text_color(gpui::white())
}

#[cfg(test)]
mod tests {
    use owncord_client::types::UserId;
    use owncord_viewmodel::Attendance;

    use super::*;

    #[test]
    fn a_tile_has_the_users_own_name_and_a_line_says_you() {
        let mut p = CallPerson {
            user: UserId::new(1).unwrap(),
            name: "alice".into(),
            avatar: None,
            game: None,
            there: Attendance::Here,
            me: true,
            speaking: false,
            muted: false,
            deafened: false,
            camera: true,
            live: true,
            music: false,
            blocked: false,
        };
        assert_eq!(shown_name(Some(&p)), "You");
        assert_eq!(person_name(Some(&p)), "alice");
        assert_eq!(video_name(Some(&p), false), "alice (You)");
        assert_eq!(video_name(Some(&p), true), "alice (Screen)");
        p.me = false;
        assert_eq!(video_name(Some(&p), false), "alice");
        p.me = true;
        p.name = "".into();
        assert_eq!(video_name(Some(&p), false), "You", "not known yet");
    }
}
