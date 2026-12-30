//! The controls over the pictures of a video: the row of buttons and the
//! line of the video, as Chromium draws them.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Div, Entity, Hsla, InteractiveElement as _, MouseButton, ParentElement as _, Pixels,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, black, div,
    linear_color_stop, linear_gradient, px, rgba, white,
};
use owncord_services::clips::Clips;
use owncord_ui::{PlayerIcon, Theme, player_icon, pressable};

use super::{Now, Pointer, VideoPlayer};
use crate::views::files::set_volume;
use crate::views::press_bar::{BarColors, bar};

/// The sizes of the web view's controls: a round button, the row of them
/// above the lower edge, and the line below it.
const BUTTON: Pixels = px(36.);
const ROW: Pixels = px(30.);
const LINE: Pixels = px(14.);

/// Under the pointer, and behind the volume.
const FILM: u32 = 0x2021_24b5;

impl VideoPlayer {
    fn button(&self, part: &str, icon: PlayerIcon, cx: &App) -> Stateful<Div> {
        let name = self.part(part);
        pressable(div().id(SharedString::from(name.clone())), cx)
            .debug_selector(move || name)
            .size(BUTTON)
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            // It is no press on the picture under it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(player_icon(icon, px(20.)))
    }

    /// The row of buttons and the line under it.
    pub(super) fn controls(
        &self,
        now: &Now,
        wide: bool,
        held: &Entity<Pointer>,
        cx: &mut App,
    ) -> Div {
        let t = *Theme::of(cx);
        let corners = if self.full { px(0.) } else { t.radius.md };
        let film: Hsla = rgba(FILM).into();
        let shade = |height: f32| {
            let height = px(height);
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .w_full()
                .h(height)
                .max_h_full()
                .rounded_b(corners)
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(black().opacity(0.), 0.),
                    linear_color_stop(black().opacity(0.8), 1.),
                ))
        };
        let play = if now.playing {
            PlayerIcon::Pause
        } else {
            PlayerIcon::Play
        };
        let fill = if self.full {
            PlayerIcon::Shrink
        } else {
            PlayerIcon::Fill
        };
        let (session, place, full) = (self.session, self.place, self.full);
        let (on_play, on_fill, clip) = (
            self.attachment.clone(),
            self.attachment.clone(),
            self.attachment.id.clone(),
        );
        let seek = move |f: f32, cx: &mut App| Clips::seek(session, &clip, f, cx);
        let line = BarColors {
            all: white().opacity(0.3),
            done: white(),
        };
        div()
            .absolute()
            .inset_0()
            .child(shade(105.))
            .child(shade(75.))
            .child(
                self.button("play", play, cx)
                    .absolute()
                    .left(px(6.))
                    .bottom(ROW)
                    .hover(move |s| s.bg(film))
                    .on_click(move |_, _, cx| Clips::toggle(session, &on_play, place, cx)),
            )
            .when(wide, |d| {
                let time = self.part("time");
                d.child(
                    div()
                        .debug_selector(move || time)
                        .absolute()
                        .left(px(48.))
                        .bottom(ROW)
                        .h(BUTTON)
                        .flex()
                        .items_center()
                        .text_size(px(14.))
                        .text_color(white())
                        .child(now.time.clone()),
                )
                .child(self.volume(line, film, held, cx))
            })
            .child(
                self.button("fill", fill, cx)
                    .absolute()
                    .right(px(6.))
                    .bottom(ROW)
                    .hover(move |s| s.bg(film))
                    .on_click(move |_, _, cx| {
                        if full {
                            Clips::leave_full_screen(cx);
                        } else {
                            Clips::fill_screen(session, &on_fill, place, cx);
                        }
                    }),
            )
            .child(
                div()
                    .absolute()
                    .bottom(LINE)
                    .left(px(16.))
                    .right(px(16.))
                    .child(
                        bar(
                            self.part("seek"),
                            now.fraction,
                            line,
                            now.active.then_some(seek),
                        )
                        .w_full(),
                    ),
            )
    }

    /// The sound: a press turns it off or on. Its line shows while the
    /// pointer is there.
    fn volume(
        &self,
        line: BarColors,
        film: Hsla,
        held: &Entity<Pointer>,
        cx: &App,
    ) -> Stateful<Div> {
        let volume = Clips::volume(cx);
        let icon = if volume > 0. {
            PlayerIcon::Sound
        } else {
            PlayerIcon::Silent
        };
        let open = held.read(cx).on_volume;
        let held = held.clone();
        div()
            .id(SharedString::from(self.part("sound")))
            .absolute()
            .right(px(52.))
            .bottom(ROW)
            .h(BUTTON)
            .pr(px(2.))
            .rounded_full()
            .flex()
            .items_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_hover(move |on, _, cx| {
                held.update(cx, |p, cx| {
                    p.on_volume = *on;
                    cx.notify();
                });
            })
            .when(open, |d| {
                let bar = bar(self.part("volume"), volume, line, Some(set_volume));
                d.bg(film).pl(px(16.)).child(bar.w(px(52.)).mr(px(6.)))
            })
            .child(
                self.button("mute", icon, cx)
                    .on_click(|_, _, cx| Clips::toggle_mute(cx)),
            )
    }
}
