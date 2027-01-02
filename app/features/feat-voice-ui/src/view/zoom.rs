//! Zooming into a picture of the call (UI-158): Ctrl and the wheel go
//! towards the pointer, a drag moves the part that shows, and a small map
//! says which part of a shared screen that is.
//!
//! After J3vb/OwnCord `Client/src/lib/ui/zoomPan.ts` and
//! `Client/src/lib/ui/videoZoomNavigator.ts` (AGPL-3.0).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Corners, CursorStyle, DispatchPhase, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, ScrollDelta, ScrollEvent,
    Size, StatefulInteractiveElement as _, Styled as _, Window, black, canvas, div, fill, outline,
    point, px, size,
};
use owncord_ui::{Key, Text, Theme};

use super::fit::fitted;
use super::surface::{Shape, Surface};

mod touch;

/// The closest a picture comes.
const MAX: f32 = 8.;
/// One notch of the wheel.
const NOTCH: f32 = 1.15;
/// The lines a notch scrolls, and the pixels of a line.
const NOTCH_LINES: f32 = 3.;
const LINE: f32 = 20.;
/// From here on a press moves the picture.
const PANS: f32 = 1.1;
/// How far the pointer goes before a press is no click.
const SLOP: f32 = 5.;
/// The most room the map takes, and the least it is of use in.
const MAP: (f32, f32) = (192., 180.);
const LEAST_MAP: f32 = 40.;
/// The surface's room around the map: the volume below, the buttons above.
const AROUND: (f32, f32) = (24., 118.);
/// The map's distance to the bottom: above the volume.
const ABOVE_VOLUME: f32 = 42.;
/// How far an arrow key goes, and with Shift, in shares of the surface.
const ARROW: (f32, f32) = (0.05, 0.25);

/// A place or a distance in shares of the surface's width and height.
type Share = (f32, f32);

/// Which part of the surface shows, and how large.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Zoom {
    scale: f32,
    /// Where the picture's middle is, from the surface's.
    off: Share,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            scale: 1.,
            off: (0., 0.),
        }
    }
}

impl Zoom {
    pub(crate) fn scale(self) -> f32 {
        self.scale
    }

    pub(crate) fn is_in(self) -> bool {
        self.scale > 1.
    }

    /// The middle goes to `off`, as far as the surface stays covered.
    fn to(self, off: Share) -> Self {
        let most = (self.scale - 1.) / 2.;
        Self {
            off: (off.0.clamp(-most, most), off.1.clamp(-most, most)),
            ..self
        }
    }

    /// Closer by `factor`; what is at `at`, from the middle, stays there.
    fn closer(self, factor: f32, at: Share) -> Self {
        let scale = (self.scale * factor).clamp(1., MAX);
        // Rounding leaves no sliver of a zoom.
        let scale = if scale < 1.01 { 1. } else { scale };
        let k = scale / self.scale - 1.;
        let off = (
            self.off.0 - (at.0 - self.off.0) * k,
            self.off.1 - (at.1 - self.off.1) * k,
        );
        Self { scale, ..self }.to(off)
    }

    /// The rectangle `bounds` as it is zoomed.
    pub(crate) fn place(self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let Size { width, height } = bounds.size;
        let middle = bounds.center() + point(width * self.off.0, height * self.off.1);
        let to = size(width * self.scale, height * self.scale);
        Bounds::centered_at(middle, to)
    }

    /// The part of a picture that shows in `bounds`: its left and top, and
    /// its size, in shares of the picture.
    fn part(self, bounds: Bounds<Pixels>, shape: Shape) -> (Share, Share) {
        let whole = fitted(self.place(bounds), shape);
        let part = whole.intersect(&bounds);
        let across = |of: Pixels| of / whole.size.width;
        let down = |of: Pixels| of / whole.size.height;
        (
            (
                across(part.origin.x - whole.origin.x),
                down(part.origin.y - whole.origin.y),
            ),
            (across(part.size.width), down(part.size.height)),
        )
    }

    /// Shows the part of the picture around `at`, in shares of the picture.
    fn around(self, at: Share, bounds: Bounds<Pixels>, shape: Shape) -> Self {
        let whole = fitted(self.place(bounds), shape).size;
        self.to((
            (0.5 - at.0) * (whole.width / bounds.size.width),
            (0.5 - at.1) * (whole.height / bounds.size.height),
        ))
    }
}

/// The left button is down.
#[derive(Debug, Clone, Copy)]
enum Drag {
    /// On the picture: from where, and what showed then.
    Picture(Point<Pixels>, Zoom),
    /// On the map: how far from the middle of its frame.
    Map(Share),
}

/// How a surface is zoomed, and by what.
pub(crate) struct Zooming {
    zoom: Zoom,
    /// There is a map: a shared screen.
    map: bool,
    drag: Option<Drag>,
    /// The last press moved the picture.
    dragged: bool,
    /// The press is a tap of a finger that means no click.
    no_click: bool,
    /// Where the surface and its map were drawn last.
    pub(crate) bounds: Rc<Cell<Bounds<Pixels>>>,
    map_bounds: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    /// Takes the keys when the map goes.
    back: FocusHandle,
}

impl Zooming {
    pub(crate) fn new(map: bool, back: FocusHandle, cx: &App) -> Self {
        Self {
            zoom: Zoom::default(),
            map,
            drag: None,
            dragged: false,
            no_click: false,
            bounds: Rc::default(),
            map_bounds: Rc::default(),
            focus: cx.focus_handle().tab_stop(true),
            back,
        }
    }

    pub(crate) fn zoom(&self) -> Zoom {
        self.zoom
    }
}

fn from_middle(at: Point<Pixels>, bounds: Bounds<Pixels>) -> Share {
    let from = at - bounds.center();
    (from.x / bounds.size.width, from.y / bounds.size.height)
}

/// Where `at` is in `bounds`, in shares of it.
fn within(at: Point<Pixels>, bounds: Bounds<Pixels>) -> Share {
    let from = at - bounds.origin;
    (from.x / bounds.size.width, from.y / bounds.size.height)
}

/// The size of the map of a picture of `shape` in a surface of `room`.
fn map_size(room: Size<Pixels>, shape: Shape) -> Option<Size<Pixels>> {
    let ratio = shape.ratio();
    let most = (
        MAP.0.min(f32::from(room.width) - AROUND.0),
        MAP.1.min(f32::from(room.height) - AROUND.1),
    );
    let width = most.0.min(most.1 * ratio).floor();
    let height = (width / ratio).floor();
    (width >= LEAST_MAP && height >= LEAST_MAP / 2.).then(|| size(px(width), px(height)))
}

impl Surface {
    /// Whether it is zoomed in.
    pub fn zoomed(&self) -> bool {
        self.zooming.as_ref().is_some_and(|z| z.zoom.is_in())
    }

    /// Whether the last press is no click: it moved the picture, or was a tap
    /// on one that is zoomed in.
    pub fn dragged(&self) -> bool {
        self.zooming
            .as_ref()
            .is_some_and(|z| z.dragged || z.no_click)
    }

    fn set_zoom(&mut self, zoom: Zoom, window: &mut Window, cx: &mut Context<Self>) {
        let Some(z) = self.zooming.as_mut() else {
            return;
        };
        if z.zoom == zoom {
            return;
        }
        z.zoom = zoom;
        if !zoom.is_in() {
            z.drag = None;
            if z.focus.is_focused(window) {
                window.focus(&z.back, cx);
            }
        }
        cx.notify();
    }

    /// What takes the keys when the map goes.
    pub(crate) fn keys_back(&mut self, back: FocusHandle) {
        if let Some(z) = self.zooming.as_mut() {
            z.back = back;
        }
    }

    /// The whole picture again.
    pub(crate) fn reset_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_zoom(Zoom::default(), window, cx);
    }

    pub(crate) fn wheel(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(z) = self.zooming.as_ref().filter(|_| ev.modifiers.control) else {
            return;
        };
        cx.stop_propagation();
        let lines = match ev.delta {
            ScrollDelta::Lines(by) => by.y,
            ScrollDelta::Pixels(by) => f32::from(by.y) / LINE,
        };
        if !self.has_picture() {
            return;
        }
        let at = from_middle(ev.position, z.bounds.get());
        let zoom = z.zoom.closer(NOTCH.powf(lines / NOTCH_LINES), at);
        self.set_zoom(zoom, window, cx);
    }

    pub(crate) fn press(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tapped_twice(ev, window, cx) {
            return;
        }
        let Some(z) = self.zooming.as_mut() else {
            return;
        };
        z.dragged = false;
        z.drag = (z.zoom.scale > PANS).then_some(Drag::Picture(ev.position, z.zoom));
        if z.drag.is_some() {
            cx.notify();
        }
    }

    fn press_map(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let (Some(z), Some(shape)) = (self.zooming.as_mut(), self.shape) else {
            return;
        };
        window.focus(&z.focus, cx);
        let at = within(ev.position, z.map_bounds.get());
        let (from, by) = z.zoom.part(z.bounds.get(), shape);
        let off = (at.0 - from.0 - by.0 / 2., at.1 - from.1 - by.1 / 2.);
        let inside = off.0.abs() <= by.0 / 2. && off.1.abs() <= by.1 / 2.;
        z.drag = Some(Drag::Map(if inside { off } else { (0., 0.) }));
        self.dragged_to(ev.position, window, cx);
        cx.notify();
    }

    /// The pointer is at `at` with the button down.
    fn dragged_to(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(z), Some(shape)) = (self.zooming.as_mut(), self.shape) else {
            return;
        };
        let bounds = z.bounds.get();
        let zoom = match z.drag {
            None => return,
            Some(Drag::Picture(from, was)) => {
                let by = at - from;
                let far = |d: Pixels| f32::from(d).abs() > SLOP;
                z.dragged |= far(by.x) || far(by.y);
                if !z.dragged {
                    return;
                }
                let by = (by.x / bounds.size.width, by.y / bounds.size.height);
                was.to((was.off.0 + by.0, was.off.1 + by.1))
            }
            Some(Drag::Map(off)) => {
                let at = within(at, z.map_bounds.get());
                z.zoom.around((at.0 - off.0, at.1 - off.1), bounds, shape)
            }
        };
        self.set_zoom(zoom, window, cx);
    }

    /// While the button is down, the whole window moves the picture. Called
    /// when the surface is painted.
    pub(crate) fn follow_drag(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.zooming.as_ref().is_none_or(|z| z.drag.is_none()) {
            return;
        }
        let me = cx.entity().downgrade();
        let over = me.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                me.update(cx, |s, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        s.dragged_to(ev.position, window, cx);
                    } else {
                        s.let_go(cx);
                    }
                })
                .ok();
            }
        });
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                over.update(cx, |s, cx| s.let_go(cx)).ok();
            }
        });
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        if (self.zooming.as_mut()).is_some_and(|z| z.drag.take().is_some()) {
            cx.notify();
        }
    }

    fn map_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(z) = &self.zooming else {
            return;
        };
        let step = if ev.keystroke.modifiers.shift {
            ARROW.1
        } else {
            ARROW.0
        };
        let by = match ev.keystroke.key.as_str() {
            "left" => (step, 0.),
            "right" => (-step, 0.),
            "up" => (0., step),
            "down" => (0., -step),
            _ => return,
        };
        cx.stop_propagation();
        let zoom = z.zoom.to((z.zoom.off.0 + by.0, z.zoom.off.1 + by.1));
        self.set_zoom(zoom, window, cx);
    }

    /// The pointer over a picture that a press moves.
    pub(crate) fn cursor(&self) -> Option<CursorStyle> {
        let z = self.zooming.as_ref()?;
        match z.drag {
            Some(_) => Some(CursorStyle::ClosedHand),
            None => (z.zoom.scale > PANS).then_some(CursorStyle::OpenHand),
        }
    }

    /// The map, while it is of use.
    pub(crate) fn zoom_map(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let z = self.zooming.as_ref().filter(|z| z.map && z.zoom.is_in())?;
        let (image, shape) = self.image.clone().zip(self.shape)?;
        let at = map_size(z.bounds.get().size, shape)?;
        let t = *Theme::of(cx);
        let (from, by) = z.zoom.part(z.bounds.get(), shape);
        let bounds = Rc::clone(&z.map_bounds);
        let frame = t.colors.accent;
        let percent = format!("{:.0}", z.zoom.scale * 100.);
        let percent = Text::new(Key::Percent).arg("percent", percent);
        let map = canvas(
            move |at, _, _| bounds.set(at),
            move |at, (), window, _| {
                window
                    .paint_image(at, at, Corners::default(), image, 0, false)
                    .ok();
                let (w, h) = (at.size.width, at.size.height);
                let part = Bounds {
                    origin: at.origin + point(w * from.0, h * from.1),
                    size: size(w * by.0, h * by.1),
                };
                for shade in outside(at, part) {
                    window.paint_quad(fill(shade, black().opacity(0.5)));
                }
                let line = outline(part, frame, gpui::BorderStyle::Solid);
                window.paint_quad(line.border_widths(px(2.)));
            },
        );
        let border = if z.focus.is_focused(window) {
            t.colors.accent
        } else {
            t.colors.border_strong
        };
        let map = div()
            .id("zoom-map")
            .debug_selector(|| "zoom-map".into())
            .track_focus(&z.focus)
            .relative()
            .size_full()
            .cursor(match z.drag {
                Some(_) => CursorStyle::ClosedHand,
                None => CursorStyle::OpenHand,
            })
            .tooltip(owncord_ui::kit::tooltip(
                Text::new(Key::ZoomNavigate).resolve(),
            ))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_map))
            .on_key_down(cx.listener(Self::map_key))
            .child(map.size_full())
            .child(owncord_ui::finger::finger_drags());
        let reset = owncord_ui::pressable(div().id("zoom-reset"), cx)
            .debug_selector(|| "zoom-reset".into())
            .px(px(4.))
            .rounded(t.radius.sm)
            .cursor_pointer()
            .hover(|s| s.bg(gpui::white().opacity(0.16)))
            .on_click(cx.listener(|s, ev: &ClickEvent, window, cx| {
                // It goes with the map.
                if ev.is_keyboard()
                    && let Some(z) = &s.zooming
                {
                    window.focus(&z.back, cx);
                }
                s.reset_zoom(window, cx);
            }))
            .child(Text::new(Key::ZoomReset).resolve());
        Some(
            div()
                .id("zoom")
                // A press here is not one on the picture.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .absolute()
                .right(px(6.))
                .bottom(px(ABOVE_VOLUME))
                .rounded(t.radius.sm)
                .overflow_hidden()
                .border_1()
                .border_color(border)
                .bg(black())
                .text_size(t.text.sm)
                .text_color(gpui::white())
                .flex()
                .flex_col()
                .items_center()
                .child(div().w(at.width).h(at.height).child(map))
                .child(
                    div()
                        .w_full()
                        .min_w(px(104.))
                        .px(px(6.))
                        .py(px(4.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(percent.resolve())
                        .child(reset),
                )
                .into_any_element(),
        )
    }
}

/// `all` without `part`: above it, below it, left and right.
fn outside(all: Bounds<Pixels>, part: Bounds<Pixels>) -> [Bounds<Pixels>; 4] {
    let rect =
        |left, top, right, bottom| Bounds::from_corners(point(left, top), point(right, bottom));
    [
        rect(all.left(), all.top(), all.right(), part.top()),
        rect(all.left(), part.bottom(), all.right(), all.bottom()),
        rect(all.left(), part.top(), part.left(), part.bottom()),
        rect(part.right(), part.top(), all.right(), part.bottom()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn room() -> Bounds<Pixels> {
        Bounds {
            origin: point(px(100.), px(50.)),
            size: size(px(400.), px(200.)),
        }
    }

    #[test]
    fn what_is_under_the_pointer_stays_there() {
        let zoom = Zoom::default().closer(2., (0.25, -0.1));
        // The place 0.25 from the middle is now twice as far from the
        // picture's middle, which moved by as much.
        assert!(close(zoom.off.0, -0.25) && close(zoom.off.1, 0.1));
        let on = zoom.closer(1.5, (0.25, -0.1));
        assert!(close(on.off.0 + 0.25 * 3., 0.25));
        // Back out: whole and in the middle, whatever the pointer is on.
        assert_eq!(on.closer(0.1, (-0.5, 0.5)), Zoom::default());
        assert!(close(on.closer(100., (0., 0.)).scale, MAX));
    }

    #[test]
    fn the_surface_stays_covered() {
        let zoom = Zoom::default().closer(2., (0., 0.));
        let far = zoom.to((9., -9.));
        assert_eq!(far.off, (0.5, -0.5));
        let at = far.place(room());
        assert_eq!(at.origin, point(px(100.), px(-150.)));
        assert_eq!(at.size, size(px(800.), px(400.)));
    }

    #[test]
    fn the_map_frames_the_part_that_shows() {
        // A picture as wide as half the surface, with bars at its sides.
        let shape = Shape(100, 100);
        let zoom = Zoom::default().closer(4., (0., 0.));
        let (from, by) = zoom.part(room(), shape);
        assert!(close(by.0, 0.5) && close(by.1, 0.25));
        assert!(close(from.0, 0.25) && close(from.1, 0.375));
        // Its left top corner goes to the middle of the surface.
        let corner = zoom.around((0., 0.), room(), shape);
        let ((left, top), _) = corner.part(room(), shape);
        assert!(close(left, 0.) && close(top, 0.));
        let there = zoom.around((0.5, 0.5), room(), shape);
        assert!(close(there.off.0, 0.) && close(there.off.1, 0.));
    }

    #[test]
    fn the_map_fits_or_is_left_out() {
        let map = |w: f32, h: f32, shape| map_size(size(px(w), px(h)), shape);
        let wide = Shape(1920, 1080);
        assert_eq!(map(800., 500., wide), Some(size(px(192.), px(108.))));
        let small = map(300., 180., wide).unwrap();
        assert!(small.height <= px(180. - AROUND.1) && small.width >= px(LEAST_MAP));
        assert_eq!(map(300., 130., wide), None);
        assert_eq!(map(60., 500., wide), None);
    }
}
