//! Choosing the part of a picture that shows (UI-82): the picture under a
//! round or wide frame that stays put. The picture is dragged, the wheel,
//! the slider and the arrow keys work too. The frame is always filled.

use std::sync::Arc;

use gpui::{
    App, AppContext as _, Context, DispatchPhase, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, ParentElement as _, Pixels, Point, Render, RenderImage, ScrollEvent, Styled as _,
    StyledImage as _, Window, canvas, div, img, px, rgba,
};
use owncord_client::images::Part;

use crate::kit::{IconName, SliderField, icon};
use crate::text::{Key, Text};
use crate::theme::Theme;

/// The size of the box the picture is shown in, where the window has room.
const STAGE: (f32, f32) = (390., 280.);
/// What a dialog has beside that box, and the room under or over it for the
/// wheel to scroll a dialog that is higher than the window: on the box it
/// zooms.
const BESIDE: (f32, f32) = (50., 120.);
/// The room kept around the frame.
const ROOM: f32 = 14.;
/// How far the picture zooms in, as a percentage of just filling the frame.
const MAX_ZOOM: i64 = 400;
/// One press of an arrow key moves the picture this far.
const STEP: f32 = 12.;
/// Wide enough to shade the stage's corners from any frame's edge.
const SHADE: f32 = 400.;

/// The frame's shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CropFrame {
    /// A circle.
    Round,
    /// A box this many times as wide as it is high.
    Wide(f32),
}

impl CropFrame {
    fn ratio(self) -> f32 {
        match self {
            Self::Round => 1.,
            Self::Wide(ratio) => ratio,
        }
    }

    /// Its size on a stage of `stage`.
    fn size(self, stage: (f32, f32)) -> (f32, f32) {
        let (w, h) = (stage.0 - 2. * ROOM, stage.1 - 2. * ROOM);
        let ratio = self.ratio();
        if w / h > ratio {
            (h * ratio, h)
        } else {
            (w, w / ratio)
        }
    }
}

/// The box for the picture in a window of `area`.
fn stage_in(area: (f32, f32)) -> (f32, f32) {
    let side = |most: f32, area: f32, beside: f32| most.min(area - beside).max(4. * ROOM);
    (
        side(STAGE.0, area.0, BESIDE.0),
        side(STAGE.1, area.1, BESIDE.1),
    )
}

/// Where the frame stands on the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placing {
    /// The part at zoom 1: the frame's shape, as large as the picture has.
    full: (f32, f32),
    zoom: f32,
    /// The frame's middle, in shares of the picture.
    middle: (f32, f32),
}

impl Placing {
    /// The middle of a `width` x `height` picture in a frame of `ratio`.
    fn new(width: f32, height: f32, ratio: f32) -> Self {
        let picture = width.max(1.) / height.max(1.);
        Self {
            full: ((ratio / picture).min(1.), (picture / ratio).min(1.)),
            zoom: 1.,
            middle: (0.5, 0.5),
        }
    }

    fn part(self) -> Part {
        let (width, height) = (self.full.0 / self.zoom, self.full.1 / self.zoom);
        Part {
            left: self.middle.0 - width / 2.,
            top: self.middle.1 - height / 2.,
            width,
            height,
        }
    }

    /// With the frame inside the picture.
    fn held(mut self) -> Self {
        let part = self.part();
        let hold = |middle: f32, size: f32| middle.clamp(size / 2., 1. - size / 2.);
        self.middle = (
            hold(self.middle.0, part.width),
            hold(self.middle.1, part.height),
        );
        self
    }

    /// After the picture moved by (`dx`, `dy`) under a frame of `frame`.
    fn moved(mut self, (dx, dy): (f32, f32), frame: (f32, f32)) -> Self {
        let part = self.part();
        self.middle.0 -= dx * part.width / frame.0;
        self.middle.1 -= dy * part.height / frame.1;
        self.held()
    }

    /// Zoomed to `percent` around the frame's middle.
    #[expect(clippy::cast_precision_loss, reason = "at most MAX_ZOOM")]
    fn zoomed(mut self, percent: i64) -> Self {
        self.zoom = percent.clamp(100, MAX_ZOOM) as f32 / 100.;
        self.held()
    }
}

/// The picture under its frame.
pub struct CropView {
    picture: Arc<RenderImage>,
    frame: CropFrame,
    /// The size of the box, as drawn last.
    stage: (f32, f32),
    placing: Placing,
    zoom: SliderField,
    /// The pointer's last place while it drags.
    drag: Option<Point<Pixels>>,
    focus: FocusHandle,
}

impl std::fmt::Debug for CropView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CropView")
            .field("frame", &self.frame)
            .field("placing", &self.placing)
            .finish_non_exhaustive()
    }
}

impl CropView {
    /// `picture`, `width` x `height`, with its middle in `frame`.
    #[expect(clippy::cast_precision_loss, reason = "sides of a decoded picture")]
    pub fn new(
        picture: Arc<RenderImage>,
        (width, height): (u32, u32),
        frame: CropFrame,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let zoom = SliderField::new(100, MAX_ZOOM, 1, 100, cx);
        cx.new(|cx: &mut Context<Self>| {
            zoom.subscribe(window, cx, |this, percent, _, cx| {
                this.placing = this.placing.zoomed(percent);
                cx.notify();
            })
            .detach();
            cx.on_release(|this: &mut Self, cx| cx.drop_image(Arc::clone(&this.picture), None))
                .detach();
            Self {
                picture,
                frame,
                stage: STAGE,
                placing: Placing::new(width as f32, height as f32, frame.ratio()),
                zoom,
                drag: None,
                focus: cx.focus_handle().tab_stop(true),
            }
        })
    }

    /// The part inside the frame.
    pub fn part(&self) -> Part {
        self.placing.part()
    }

    /// Takes the keyboard.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    fn move_by(&mut self, by: (f32, f32), cx: &mut Context<Self>) {
        self.placing = self.placing.moved(by, self.frame.size(self.stage));
        cx.notify();
    }

    fn zoom_by(&mut self, percent: i64, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.zoom.value(cx);
        let next = (now + percent).clamp(100, MAX_ZOOM);
        self.zoom.set_value(next, window, cx);
        self.placing = self.placing.zoomed(next);
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The arrow says where the frame looks, so the picture goes the
        // other way.
        match ev.keystroke.key.as_str() {
            "left" => self.move_by((STEP, 0.), cx),
            "right" => self.move_by((-STEP, 0.), cx),
            "up" => self.move_by((0., STEP), cx),
            "down" => self.move_by((0., -STEP), cx),
            "+" | "=" => self.zoom_by(10, window, cx),
            "-" => self.zoom_by(-10, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn on_wheel(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let up = f32::from(ev.delta.pixel_delta(px(20.)).y);
        if up != 0. {
            #[expect(clippy::cast_possible_truncation, reason = "held to 50")]
            let percent = (up / 2.).clamp(-50., 50.).round() as i64;
            self.zoom_by(percent, window, cx);
        }
        cx.stop_propagation();
    }

    /// Follows the pointer over the whole window while it drags.
    fn follow_drag(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (moved, released) = (cx.entity().downgrade(), cx.entity().downgrade());
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let held = ev.pressed_button == Some(MouseButton::Left);
                    drop(moved.update(cx, |this, cx| {
                        if let Some(from) = this.drag.take().filter(|_| held) {
                            this.drag = Some(ev.position);
                            let by = ev.position - from;
                            this.move_by((f32::from(by.x), f32::from(by.y)), cx);
                        }
                    }));
                });
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                        drop(released.update(cx, |this, cx| {
                            this.drag = None;
                            cx.notify();
                        }));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn stage(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = Theme::of(cx).colors;
        let part = self.part();
        let stage = self.stage;
        let frame = self.frame.size(stage);
        let at = ((stage.0 - frame.0) / 2., (stage.1 - frame.1) / 2.);
        let shown = (frame.0 / part.width, frame.1 / part.height);
        let corner = |out: f32| match self.frame {
            CropFrame::Round => px(frame.0 / 2. + out),
            CropFrame::Wide(_) => px(out),
        };
        // One ring as wide as the stage shades what is outside the frame.
        let shade = div()
            .absolute()
            .left(px(at.0 - SHADE))
            .top(px(at.1 - SHADE))
            .w(px(frame.0 + 2. * SHADE))
            .h(px(frame.1 + 2. * SHADE))
            .border(px(SHADE))
            .border_color(rgba(0x0000_008c))
            .rounded(corner(SHADE));
        let line = div()
            .absolute()
            .left(px(at.0))
            .top(px(at.1))
            .w(px(frame.0))
            .h(px(frame.1))
            .border_2()
            .border_color(if self.focus.is_focused(window) {
                c.accent_text
            } else {
                gpui::white()
            })
            .rounded(corner(0.));
        div()
            .id("crop-stage")
            .debug_selector(|| "crop-stage".into())
            .relative()
            .w(px(stage.0))
            .h(px(stage.1))
            .flex_none()
            .overflow_hidden()
            .bg(c.bg_tertiary)
            .cursor_grab()
            .track_focus(&self.focus)
            .child(
                img(Arc::clone(&self.picture))
                    .absolute()
                    .left(px(at.0 - part.left * shown.0))
                    .top(px(at.1 - part.top * shown.1))
                    .w(px(shown.0))
                    .h(px(shown.1))
                    .max_w(px(shown.0))
                    .object_fit(ObjectFit::Fill),
            )
            .child(shade)
            .child(line)
            .child(crate::finger::finger_drags())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.focus(window, cx);
                    this.drag = Some(ev.position);
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(Self::on_wheel))
            .on_key_down(cx.listener(Self::on_key))
            .children(self.drag.is_some().then(|| Self::follow_drag(cx)))
    }
}

impl Render for CropView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = window.viewport_size();
        self.stage = stage_in((f32::from(area.width), f32::from(area.height)));
        let t = *Theme::of(cx);
        let muted = t.colors.text_muted;
        let end = |size: f32| {
            div()
                .flex_none()
                .text_color(muted)
                .child(icon(IconName::Image).size(px(size)))
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(t.space.s3)
            .child(self.stage(window, cx))
            .child(
                div()
                    .text_size(t.text.sm)
                    .text_color(muted)
                    .child(Text::new(Key::CropHelp).resolve()),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(t.space.s3)
                    .child(end(16.))
                    .child(
                        div()
                            .debug_selector(|| "crop-zoom".into())
                            .flex_1()
                            .child(self.zoom.render()),
                    )
                    .child(end(22.)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.001
    }

    #[test]
    fn the_box_leaves_a_small_window_some_room() {
        assert_eq!(stage_in((1280., 800.)), STAGE);
        assert_eq!(stage_in((640., 480.)), STAGE);
        assert_eq!(stage_in((320., 240.)), (270., 120.));
        let (w, h) = CropFrame::Round.size(stage_in((10., 10.)));
        assert!(w > 0. && h > 0.);
    }

    #[test]
    fn the_middle_of_any_picture_fills_the_frame() {
        let wide = Placing::new(2000., 1000., 1.).part();
        assert!(near(wide.width, 0.5) && near(wide.height, 1.) && near(wide.left, 0.25));
        let high = Placing::new(500., 1000., 2.5).part();
        assert!(near(high.width, 1.) && near(high.height, 0.2) && near(high.top, 0.4));
    }

    #[test]
    fn the_frame_never_leaves_the_picture() {
        let at = Placing::new(2000., 1000., 1.).moved((9999., 9999.), (252., 252.));
        assert!(near(at.part().left, 0.) && near(at.part().top, 0.));
        // Zoomed in at the corner, then out again.
        let corner = at.zoomed(400).moved((-9999., -9999.), (252., 252.));
        assert!(near(corner.part().left, 0.875) && near(corner.part().top, 0.75));
        let out = corner.zoomed(100).part();
        assert!(near(out.left, 0.5) && near(out.top, 0.));
    }

    #[test]
    fn the_picture_follows_the_pointer() {
        // 252 px of frame show half of the width: 25.2 px are a twentieth.
        let at = Placing::new(2000., 1000., 1.).moved((25.2, 0.), (252., 252.));
        assert!(near(at.part().left, 0.2));
    }
}
