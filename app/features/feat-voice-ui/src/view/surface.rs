//! One picture of the call on the screen (section 9.6, path B): a view of a
//! camera or a shared screen, asked for in the size it is drawn at. Each
//! picture becomes a GPUI image of its own; the one before it is released.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, AsyncWindowContext, Bounds, Context, Corners, Entity, EventEmitter,
    FocusHandle, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels,
    Render, RenderImage, Styled as _, Subscription, Task, WeakEntity, Window, canvas, div, point,
    prelude::FluentBuilder as _, px, size,
};
use owncord_client::images::picture_frame;
use owncord_client::types::{Arrived, PictureSize, VideoKind, VideoSource, VideoState, VideoView};
use owncord_viewmodel::{CallGrid, ViewModels};

use self::own_screen::OwnScreen;
use super::stream_info::StreamChip;
use super::zoom::{Zoom, Zooming};
use crate::{CallActions, ScreenShares};

pub(crate) mod awake;
mod in_step;
mod own_screen;

/// The most pictures' pixels per point of the screen: more is not seen.
const MAX_SCALE: f32 = 2.0;

/// A surface whose new picture is not drawn for this long is not on the
/// screen: it asks for no more until it is drawn again. So whatever
/// covers or removes it, nothing is received, and no camera stays on, for a
/// picture nobody sees.
const UNSEEN: Duration = Duration::from_secs(1);

/// How often the pictures that arrive are counted.
const COUNT_EVERY: Duration = Duration::from_secs(1);

/// A bar up to this share of the surface is filled with the picture.
const SLIVER: f32 = 0.04;

/// The pictures of a surface have another shape: width and height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape(pub u32, pub u32);

impl Shape {
    #[expect(clippy::cast_precision_loss, reason = "picture sizes are small")]
    pub(crate) fn ratio(self) -> f32 {
        self.0.max(1) as f32 / self.1.max(1) as f32
    }
}

/// What arrives of a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    /// The size it is sent in.
    pub size: PictureSize,
    /// Pictures a second; `None` before they were counted.
    pub rate: Option<u32>,
}

/// The surface is no longer on the screen, although nobody hid it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unseen;

/// The surface.
pub struct Surface {
    view: Rc<VideoView>,
    pub(crate) image: Option<Arc<RenderImage>>,
    pub(crate) shape: Option<Shape>,
    state: VideoState,
    /// Not on the screen, whatever is drawn.
    hidden: bool,
    /// It asks for pictures: it was drawn, and nothing hid it since.
    asks: Cell<bool>,
    /// Since when it has a picture that was not drawn.
    undrawn: Cell<Option<Instant>>,
    corners: Pixels,
    /// How it is zoomed; `None` where that is not possible.
    pub(crate) zooming: Option<Zooming>,
    /// It shows the user's own shared screen.
    own_screen: Option<OwnScreen>,
    quality: Option<Quality>,
    /// Says that over the picture (UI-183).
    chip: Option<Entity<StreamChip>>,
    _counting: Option<Task<()>>,
    _pictures: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Shape> for Surface {}
impl EventEmitter<Unseen> for Surface {}

impl Surface {
    /// A surface over `view`.
    pub fn new(view: VideoView, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let view = Rc::new(view);
        let source = Rc::clone(&view);
        let pictures = cx.spawn_in(window, async move |this, cx| {
            loop {
                source.changed().await;
                let rest = this
                    .update_in(cx, |s, window, cx| {
                        s.own_screen.as_mut().map(|own| own.wait(window, cx))
                    })
                    .unwrap_or_default();
                pause(rest.unwrap_or_default(), cx).await;
                let wait = this.update(cx, |_, cx| in_step::wait(cx));
                pause(wait.unwrap_or_default(), cx).await;
                let gone = this.update_in(cx, |s, window, cx| s.refresh(window, cx));
                if gone.is_err() {
                    // The window closed; whoever still holds the surface
                    // gets no more pictures and keeps no camera on.
                    source.show(None);
                    this.update(cx, |s, _| s.asks.set(false)).ok();
                    return;
                }
            }
        });
        let subs = vec![
            cx.observe_window_visibility(window, |this, _, window, cx| {
                if window.is_visible() {
                    cx.notify();
                } else {
                    this.ask_no_more();
                }
            }),
            cx.on_release(|this, cx| {
                if let Some(image) = this.image.take() {
                    cx.drop_image(image, None);
                }
            }),
        ];
        Self {
            state: view.state(),
            view,
            image: None,
            shape: None,
            hidden: false,
            asks: Cell::new(false),
            undrawn: Cell::new(None),
            corners: px(0.),
            zooming: None,
            own_screen: None,
            quality: None,
            chip: None,
            _counting: None,
            _pictures: pictures,
            _subscriptions: subs,
        }
    }

    /// What the source does now.
    pub fn state(&self) -> VideoState {
        self.state
    }

    /// Whether a picture is drawn.
    pub fn has_picture(&self) -> bool {
        self.image.is_some()
    }

    /// Whether it shows its source to the user now.
    fn on_screen(&self) -> bool {
        self.asks.get() && self.image.is_some()
    }

    /// It gets no pictures until it is drawn again.
    fn ask_no_more(&self) {
        self.asks.set(false);
        self.view.show(None);
    }

    /// Whether it is on the screen; one that is not gets no pictures.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.hidden, hidden) == hidden {
            return;
        }
        if hidden {
            self.ask_no_more();
            if let Some(chip) = &self.chip {
                chip.update(cx, |c, cx| c.set_open(false, cx));
            }
        }
        cx.notify();
    }

    /// The radius of its corners.
    pub fn set_corners(&mut self, corners: Pixels) {
        self.corners = corners;
    }

    /// Lets the user zoom into it, with a `map` or without; `keys` has the
    /// focus when the map goes.
    pub fn allow_zoom(&mut self, map: bool, keys: FocusHandle, cx: &App) {
        self.zooming = Some(Zooming::new(map, keys, cx));
    }

    /// Counts what arrives, for [`Self::chip`].
    pub fn count(&mut self, cx: &mut Context<Self>) {
        self._counting = Some(cx.spawn(async move |this, cx| {
            let mut last: Option<(Instant, Arrived)> = None;
            loop {
                cx.background_executor().timer(COUNT_EVERY).await;
                let counted = this.update(cx, |this, cx| {
                    let now = cx.background_executor().now();
                    let newest = this.view.arrived();
                    let quality = newest.map(|n| Quality {
                        size: n.size,
                        rate: last.and_then(|(at, l)| rate(n.number, l.number, now - at)),
                    });
                    last = newest.map(|n| (now, n));
                    if std::mem::replace(&mut this.quality, quality) != quality {
                        this.say_quality(cx);
                    }
                });
                if counted.is_err() {
                    return;
                }
            }
        }));
    }

    fn say_quality(&mut self, cx: &mut Context<Self>) {
        self.chip = self.quality.map(|quality| match self.chip.take() {
            Some(chip) => {
                chip.update(cx, |c, cx| c.set_quality(quality, cx));
                chip
            }
            None => {
                let view = Rc::clone(&self.view);
                cx.new(|_| StreamChip::new(view, quality))
            }
        });
        cx.notify();
    }

    /// What arrives now, while it is counted.
    pub(crate) fn chip(&self) -> Option<&Entity<StreamChip>> {
        self.chip.as_ref()
    }

    /// Whether the list under that is open: what is over the picture stays.
    pub(crate) fn info_open(&self, cx: &App) -> bool {
        self.chip.as_ref().is_some_and(|c| c.read(cx).is_open())
    }

    /// Shows the user's own camera as in a mirror while the settings say so.
    pub fn follow_mirror(&mut self, grid: &Entity<CallGrid>, cx: &mut Context<Self>) {
        self.view.mirror(grid.read(cx).choices().mirror);
        self._subscriptions.push(cx.observe(grid, |this, grid, cx| {
            this.view.mirror(grid.read(cx).choices().mirror);
        }));
    }

    /// Takes the newest picture and state.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if self.undrawn.get().is_some_and(|at| now - at > UNSEEN) {
            self.ask_no_more();
            cx.emit(Unseen);
        }
        let state = self.view.state();
        let mut changed = std::mem::replace(&mut self.state, state) != state;
        if let Some(picture) = self.view.take() {
            let shape = Shape(picture.size.width, picture.size.height);
            let same = self.own_screen.as_mut().is_some_and(|own| {
                own.took(now);
                let drawn = self.image.as_ref().and_then(|i| i.as_bytes(0));
                self.shape == Some(shape) && drawn.is_some_and(|d| d == picture.bgra)
            });
            if !same && let Some(frame) = picture_frame(picture) {
                self.put(Some(Arc::new(RenderImage::new(vec![frame]))), window);
                self.undrawn.set(self.undrawn.get().or(Some(now)));
                changed = true;
                if self.shape.replace(shape) != Some(shape) {
                    cx.emit(shape);
                }
            }
        } else if state != VideoState::Showing && self.image.is_some() {
            // The source stopped: no old picture stays.
            self.put(None, window);
            self.reset_zoom(window, cx);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn put(&mut self, image: Option<Arc<RenderImage>>, window: &mut Window) {
        if let Some(old) = std::mem::replace(&mut self.image, image) {
            // One that cannot be released is only memory.
            window.drop_image(old).ok();
        }
    }

    /// The surface is drawn in `bounds`.
    fn drawn(&self, bounds: Bounds<Pixels>, scale: f32) {
        self.undrawn.set(None);
        if self.hidden {
            return;
        }
        let zoom = self.zooming.as_ref().map(|z| {
            z.bounds.set(bounds);
            z.zoom().scale()
        });
        self.asks.set(true);
        let scale = scale.min(MAX_SCALE) * zoom.unwrap_or(1.);
        self.view.show(Some(PictureSize {
            width: pixels(bounds.size.width, scale),
            height: pixels(bounds.size.height, scale),
        }));
    }
}

async fn pause(time: Duration, cx: &AsyncWindowContext) {
    if !time.is_zero() {
        cx.background_executor().timer(time).await;
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a size on the screen: positive and small"
)]
fn pixels(length: Pixels, scale: f32) -> u32 {
    (f32::from(length).max(0.) * scale).round() as u32
}

/// The pictures a second from number `before` to `now`, `time` later.
fn rate(now: u64, before: u64, time: Duration) -> Option<u32> {
    let new = u32::try_from(now.checked_sub(before)?).ok()?;
    let time = time.as_secs_f64();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a rate: positive and small"
    )]
    (time > 0.).then(|| (f64::from(new) / time).round() as u32)
}

/// Where a picture of `shape` goes in `bounds`: whole, in the middle.
pub(crate) fn fitted(bounds: Bounds<Pixels>, shape: Shape) -> Bounds<Pixels> {
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    #[expect(clippy::cast_precision_loss, reason = "picture sizes are small")]
    let (pw, ph) = (shape.0.max(1) as f32, shape.1.max(1) as f32);
    let k = (w / pw).min(h / ph);
    let (fw, fh) = (pw * k, ph * k);
    // A sliver is the tile's frame and rounding, not another shape.
    let fw = if w - fw < w * SLIVER { w } else { fw };
    let fh = if h - fh < h * SLIVER { h } else { fh };
    Bounds {
        origin: point(
            bounds.origin.x + px((w - fw) / 2.),
            bounds.origin.y + px((h - fh) / 2.),
        ),
        size: size(px(fw), px(fh)),
    }
}

impl Render for Surface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let image = self.image.clone().zip(self.shape);
        let corners = self.corners;
        let zoom = self.zooming.as_ref().map_or(Zoom::default(), Zooming::zoom);
        let map = self.zoom_map(window, cx);
        let painted = me.clone();
        let picture = canvas(
            move |bounds, window, cx| {
                // Windows draws one on another virtual desktop too. It is
                // drawn again as soon as it can be seen.
                if window.is_visible() {
                    me.read(cx).drawn(bounds, window.scale_factor());
                }
            },
            move |bounds, (), window, cx| {
                painted.update(cx, |s, cx| s.follow_drag(window, cx));
                let Some((image, shape)) = image else {
                    return;
                };
                let at = fitted(zoom.place(bounds), shape);
                let radius = if at == bounds { corners } else { px(0.) };
                window
                    .paint_image(at, at, Corners::all(radius), image, 0, false)
                    .ok();
            },
        );
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .when_some(self.cursor(), gpui::Styled::cursor)
            .on_scroll(cx.listener(Self::wheel))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev, _, cx| this.press(ev, cx)),
            )
            .child(picture.size_full())
            .children(map)
    }
}

/// Opens a surface over `view` of the user's own camera.
pub fn open_own(
    view: VideoView,
    models: &Entity<ViewModels>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Surface> {
    let grid = models.read(cx).call_grid.clone();
    let surface = open(view, window, cx);
    surface.update(cx, |s, cx| s.follow_mirror(&grid, cx));
    surface
}

/// Opens a surface over `view` of what somebody sends into the call.
pub(crate) fn open_in_call(view: VideoView, window: &mut Window, cx: &mut App) -> Entity<Surface> {
    let surface = open(view, window, cx);
    awake::watch(&surface, cx);
    surface
}

/// Opens a surface over `view` of `source` in the call, which may be the
/// user's own.
pub(crate) fn open_source(
    view: VideoView,
    source: VideoSource,
    models: &Entity<ViewModels>,
    (actions, shares): (&Rc<dyn CallActions>, WeakEntity<ScreenShares>),
    window: &mut Window,
    cx: &mut App,
) -> Entity<Surface> {
    let surface = open_in_call(view, window, cx);
    let grid = models.read(cx).call_grid.clone();
    if grid.read(cx).own(source) {
        surface.update(cx, |s, cx| match source.kind {
            VideoKind::Screen => {
                s.own_screen = Some(OwnScreen::new(Rc::clone(actions), shares));
            }
            _ => s.follow_mirror(&grid, cx),
        });
    }
    surface
}

/// Opens a surface over `view`.
fn open(view: VideoView, window: &mut Window, cx: &mut App) -> Entity<Surface> {
    cx.new(|cx| Surface::new(view, window, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(w: f32, h: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(10.), px(20.)),
            size: size(px(w), px(h)),
        }
    }

    #[test]
    fn a_rate_is_of_the_time_that_passed() {
        let half = Duration::from_millis(500);
        assert_eq!(rate(90, 60, half), Some(60));
        assert_eq!(rate(60, 60, half), Some(0));
        assert_eq!(rate(3, 60, half), None, "another feed");
        assert_eq!(rate(90, 60, Duration::ZERO), None);
    }

    #[test]
    fn a_picture_is_whole_and_in_the_middle() {
        assert_eq!(fitted(at(320., 180.), Shape(1280, 720)), at(320., 180.));
        let tall = fitted(at(320., 180.), Shape(720, 1280));
        assert_eq!(tall.size, size(px(101.25), px(180.)));
        assert_eq!(tall.origin.x, px(10. + (320. - 101.25) / 2.));
        // Rounding of the copy's size leaves no bar.
        assert_eq!(fitted(at(320., 180.), Shape(320, 179)), at(320., 180.));
    }
}
