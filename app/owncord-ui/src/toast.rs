//! In-app toasts (UI-35): short messages stacked in the bottom right corner,
//! drawn over everything by the window root.
//!
//! Rules ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/lib/ui/toastContainer.ts` (the look and the place are UI-35's
//! own). At most [`MAX_TOASTS`] show; a
//! toast leaves after [`DEFAULT_DURATION`] unless it is an error or asked to
//! stay; the pointer over it or the keyboard in it holds its countdown; an
//! identical repeat adds to a count instead of stacking.
//!
//! Any feature raises one with [`Toast::show`]. What the stack must stay
//! clear of marks itself: the bottom bar with [`above_here`], the DM popup
//! with [`beside_here`]. A mark lasts one frame, so whatever is not drawn any
//! more no longer counts.
//!
//! The call's own window has a stack of its own ([`Toasts::of_call`]), for
//! what is said about the call with [`Toast::show_in_call`]: a toast belongs
//! to one window, which knows whether the user is at it.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, AvailableSpace, Bounds,
    Context, DispatchPhase, Entity, FocusHandle, FontWeight, Global, HoverListenerMode,
    InteractiveElement as _, IntoElement, MouseExitEvent, MouseMoveEvent, ParentElement as _,
    Pixels, Point, Render, SharedString, Size, StatefulInteractiveElement as _, Styled as _, Task,
    WeakEntity, WeakFocusHandle, Window, WindowId, canvas, deferred, div, px, relative,
};

use crate::kit::{Button, ButtonKind, IconName, icon};
use crate::text::{Key, Text};
use crate::theme::Theme;

/// Most toasts shown at once.
pub const MAX_TOASTS: usize = 5;
/// How long a toast that leaves by itself shows.
pub const DEFAULT_DURATION: Duration = Duration::from_secs(5);
/// How long a toast fades in and out.
const FADE: Duration = Duration::from_millis(200);
/// The width of a toast, where the window has room for it.
const WIDTH: Pixels = px(340.);
/// Space between toasts, and to the DM popup beside them.
const GAP: Pixels = px(8.);
/// Space to the window's edge and the bottom bar.
const MARGIN: Pixels = px(16.);

/// What a toast is about: its icon, and whether it stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    /// Neutral news.
    Info,
    /// Something worked.
    Success,
    /// Something to watch.
    Warning,
    /// Something failed. Stays until closed.
    Error,
}

/// What a toast's button runs.
type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// A toast to show.
#[derive(Clone)]
#[must_use = "a toast appears with `show`"]
pub struct Toast {
    kind: ToastKind,
    message: SharedString,
    detail: Option<SharedString>,
    actions: Vec<(SharedString, Run)>,
    duration: Option<Duration>,
    closable: bool,
}

impl Toast {
    /// A toast of `kind` saying `message`. An error stays until closed; any
    /// other leaves after [`DEFAULT_DURATION`].
    pub fn new(kind: ToastKind, message: Text) -> Self {
        Self {
            kind,
            message: message.resolve(),
            detail: None,
            actions: Vec::new(),
            duration: (kind != ToastKind::Error).then_some(DEFAULT_DURATION),
            closable: false,
        }
    }

    /// A second, quieter line.
    pub fn detail(mut self, detail: Text) -> Self {
        self.detail = Some(detail.resolve());
        self
    }

    /// A button that does something about the message; it closes the toast,
    /// then runs `run`. Buttons stand in the order they are added.
    pub fn action(mut self, label: Text, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.actions.push((label.resolve(), Rc::new(run)));
        self
    }

    /// Shows the toast for `time` instead.
    pub fn lasting(mut self, time: Duration) -> Self {
        self.duration = Some(time);
        self
    }

    /// Keeps the toast until it is closed.
    pub fn sticky(mut self) -> Self {
        self.duration = None;
        self
    }

    /// A close button on a toast that also leaves by itself.
    pub fn closable(mut self) -> Self {
        self.closable = true;
        self
    }

    /// Shows the toast. Without the UI layer (a test that did not start it)
    /// nothing happens.
    pub fn show(self, cx: &mut App) -> ToastId {
        let Some(toasts) = Toasts::global(cx) else {
            return ToastId(0);
        };
        toasts.update(cx, |t, cx| t.push(self, cx))
    }

    /// Shows the toast in the call's own window, or in the main one while the
    /// call has none.
    pub fn show_in_call(self, cx: &mut App) -> ToastId {
        let call = cx.try_global::<CallToasts>().and_then(|t| t.0.upgrade());
        match call {
            Some(toasts) => toasts.update(cx, |t, cx| t.push(self, cx)),
            None => self.show(cx),
        }
    }

    fn is_sticky(&self) -> bool {
        self.duration.is_none()
    }

    /// Whether `other` says the same thing (its button may differ).
    fn same_as(&self, other: &Self) -> bool {
        self.kind == other.kind && self.message == other.message && self.detail == other.detail
    }
}

/// Names a shown toast, to close it early with [`dismiss`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToastId(u64);

/// Closes toast `id`; nothing happens when it is gone already.
pub fn dismiss(id: ToastId, cx: &mut App) {
    if let Some(toasts) = Toasts::global(cx) {
        toasts.update(cx, |t, cx| t.leave(id, cx));
    }
}

/// Closes every toast.
pub fn clear(cx: &mut App) {
    if let Some(toasts) = Toasts::global(cx) {
        toasts.update(cx, |t, cx| t.clear(cx));
    }
}

/// A shown toast, for tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// Its kind.
    pub kind: ToastKind,
    /// Its message.
    pub message: String,
    /// How many identical toasts it stands for.
    pub count: u32,
}

/// The toasts that show, oldest first, without those fading out.
pub fn shown(cx: &App) -> Vec<Shown> {
    Toasts::global(cx).map_or_else(Vec::new, |t| t.read(cx).shown())
}

struct Entry {
    id: ToastId,
    toast: Toast,
    count: u32,
    /// Closed: fading out until its countdown ends.
    leaving: bool,
    /// The time left when the countdown last stopped; `None` for a toast
    /// that stays.
    left: Option<Duration>,
    /// Since when the countdown runs; `None` while it is held.
    running: Option<Instant>,
    hovered: bool,
    /// Holds the keyboard focus of the toast's buttons.
    focus: FocusHandle,
    focused: bool,
}

impl Entry {
    fn deadline(&self) -> Option<Instant> {
        Some(self.running? + self.left?)
    }

    fn stop(&mut self, now: Instant) {
        if let (Some(since), Some(left)) = (self.running.take(), self.left) {
            self.left = Some(left.saturating_sub(now.saturating_duration_since(since)));
        }
    }

    /// Runs the countdown unless the user is at the toast. A toast on its
    /// way out is never held.
    fn sync(&mut self, pointer: bool, now: Instant) {
        if self.leaving || !((self.hovered && pointer) || self.focused) {
            if self.running.is_none() {
                self.running = Some(now);
            }
        } else {
            self.stop(now);
        }
    }
}

/// What the toasts stay clear of, as the frame being drawn told it.
#[derive(Debug, Default, Clone, Copy)]
struct Marks {
    /// The bottom bar.
    bar: Option<Bounds<Pixels>>,
    /// The DM popup.
    popup: Option<Bounds<Pixels>>,
}

/// The app's toasts, and the view that draws them (the window root adds it
/// last, over everything).
pub struct Toasts {
    entries: Vec<Entry>,
    last_id: u64,
    marks: Marks,
    /// What had the keyboard before a toast took it.
    back_to: Option<WeakFocusHandle>,
    /// Whether the pointer is in the window. A toast counts as hovered until
    /// the pointer moves off it, so also after the pointer left the window
    /// straight from the toast.
    pointer: bool,
    /// The window that drew them last, and whether it had the pointer then.
    window: Option<(WindowId, bool)>,
    /// The bottom of the window that stays free.
    floor: Pixels,
    tick: Option<Task<()>>,
}

struct GlobalToasts(Entity<Toasts>);

impl Global for GlobalToasts {}

/// Those of the call's own window, while that is open.
struct CallToasts(WeakEntity<Toasts>);

impl Global for CallToasts {}

/// Creates the app's toasts.
pub(crate) fn init(cx: &mut App) {
    let toasts = cx.new(|_| Toasts::above(px(0.)));
    cx.set_global(GlobalToasts(toasts));
}

impl Toasts {
    /// The app's toasts, for the window root to draw.
    pub fn global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalToasts>().map(|g| g.0.clone())
    }

    /// The toasts of the call's own window, for its root to draw over
    /// everything but the lowest `floor`. They are there until it lets go of
    /// them.
    pub fn of_call(floor: Pixels, cx: &mut App) -> Entity<Self> {
        let toasts = cx.new(|_| Self::above(floor));
        cx.set_global(CallToasts(toasts.downgrade()));
        toasts
    }

    fn above(floor: Pixels) -> Self {
        Self {
            entries: Vec::new(),
            last_id: 0,
            marks: Marks::default(),
            back_to: None,
            pointer: false,
            window: None,
            floor,
            tick: None,
        }
    }

    /// Those that show, oldest first, without those fading out.
    pub fn shown(&self) -> Vec<Shown> {
        self.live()
            .map(|e| Shown {
                kind: e.toast.kind,
                message: e.toast.message.to_string(),
                count: e.count,
            })
            .collect()
    }

    fn live(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| !e.leaving)
    }

    fn push(&mut self, toast: Toast, cx: &mut Context<Self>) -> ToastId {
        let now = cx.background_executor().now();
        if let Some(e) = self
            .entries
            .iter_mut()
            .find(|e| !e.leaving && e.toast.same_as(&toast))
        {
            // A repeat gets its full reading time and its own button.
            e.count = e.count.saturating_add(1);
            e.running = None;
            e.left = toast.duration;
            e.toast = toast;
            e.sync(self.pointer, now);
            let id = e.id;
            self.changed(cx);
            return id;
        }
        self.last_id += 1;
        let id = ToastId(self.last_id);
        while self.live().count() >= MAX_TOASTS {
            // The oldest that would leave by itself gives way. With only
            // staying toasts left, a new one that stays takes the oldest's
            // place, and one that would leave by itself is not shown.
            let oldest = self
                .live()
                .find(|e| !e.toast.is_sticky())
                .or_else(|| self.live().next().filter(|_| toast.is_sticky()))
                .map(|e| e.id);
            let Some(oldest) = oldest else {
                return id;
            };
            self.leave(oldest, cx);
        }
        let mut entry = Entry {
            id,
            left: toast.duration,
            // The keyboard can reach one that would leave, and hold it.
            focus: cx.focus_handle().tab_stop(!toast.is_sticky()),
            toast,
            count: 1,
            leaving: false,
            running: None,
            hovered: false,
            focused: false,
        };
        entry.sync(self.pointer, now);
        self.entries.push(entry);
        self.changed(cx);
        id
    }

    /// Starts the way out of toast `id`; `false` when it was on it already.
    fn leave(&mut self, id: ToastId, cx: &mut Context<Self>) -> bool {
        let now = cx.background_executor().now();
        let Some(e) = self.entries.iter_mut().find(|e| e.id == id && !e.leaving) else {
            return false;
        };
        e.leaving = true;
        e.left = Some(FADE);
        e.running = Some(now);
        self.changed(cx);
        true
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<_> = self.live().map(|e| e.id).collect();
        for id in ids {
            self.leave(id, cx);
        }
    }

    /// A toast's button was used: the keyboard goes back to where it was.
    /// `false` when the toast was fading out already.
    fn close(&mut self, id: ToastId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let had_focus = self
            .entries
            .iter()
            .any(|e| e.id == id && e.focus.contains_focused(window, cx));
        if had_focus && let Some(back) = self.back_to.as_ref().and_then(WeakFocusHandle::upgrade) {
            window.focus(&back, cx);
        }
        self.leave(id, cx)
    }

    fn hover(&mut self, id: ToastId, hovered: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.hovered = hovered;
            e.sync(self.pointer, now);
            self.arm(cx);
        }
    }

    /// The pointer came into the window or left it.
    fn pointer(&mut self, inside: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.pointer, inside) == inside || self.entries.is_empty() {
            return;
        }
        let now = cx.background_executor().now();
        for e in &mut self.entries {
            e.sync(inside, now);
        }
        self.arm(cx);
    }

    /// Follows the window: GPUI draws it again when the pointer leaves it,
    /// which not every platform also sends as an event.
    fn follow_window(&mut self, window: &Window, cx: &mut Context<Self>) {
        let id = window.window_handle().window_id();
        let inside = window.is_window_hovered();
        match self.window.replace((id, inside)) {
            Some((before, _)) if before != id => {
                // A new window (the old one closed to the tray) tells what
                // is hovered from nothing.
                for e in &mut self.entries {
                    e.hovered = false;
                }
                self.pointer = true;
                self.pointer(false, cx);
            }
            Some((_, true)) if !inside => self.pointer(false, cx),
            _ => {}
        }
    }

    /// Follows the keyboard; GPUI draws the window again when it moves.
    fn follow_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.entries.is_empty() {
            return;
        }
        let now = cx.background_executor().now();
        let mut moved = false;
        for e in &mut self.entries {
            let focused = e.focus.contains_focused(window, cx);
            if focused != e.focused {
                e.focused = focused;
                e.sync(self.pointer, now);
                moved = true;
            }
        }
        if !self.entries.iter().any(|e| e.focused) {
            self.back_to = window.focused(cx).map(|f| f.downgrade());
        }
        if moved {
            self.arm(cx);
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.arm(cx);
        cx.notify();
    }

    /// Sleeps until the next countdown ends; nothing runs while no toast
    /// counts down.
    fn arm(&mut self, cx: &mut Context<Self>) {
        let next = self.entries.iter().filter_map(Entry::deadline).min();
        self.tick = next.map(|at| {
            let clock = cx.background_executor().clone();
            let sleep = clock.timer(at.saturating_duration_since(clock.now()));
            cx.spawn(async move |this, cx| {
                sleep.await;
                drop(this.update(cx, Self::expire));
            })
        });
    }

    fn expire(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let over = |e: &Entry| e.deadline().is_some_and(|at| at <= now);
        self.entries.retain(|e| !(e.leaving && over(e)));
        for e in self.entries.iter_mut().filter(|e| over(e)) {
            e.leaving = true;
            e.left = Some(FADE);
            e.running = Some(now);
        }
        self.changed(cx);
    }

    fn card(&self, e: &Entry, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = e.id;
        let (glyph, tint) = match e.toast.kind {
            ToastKind::Info => (IconName::Info, c.accent),
            ToastKind::Success => (IconName::CircleCheck, c.green),
            ToastKind::Warning => (IconName::TriangleAlert, c.yellow),
            ToastKind::Error => (IconName::CircleX, c.red),
        };
        let text = div()
            .flex_1()
            .min_w_0()
            .child(e.toast.message.clone())
            .children(e.toast.detail.clone().map(|detail| {
                div()
                    .mt(px(2.))
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(detail)
            }));
        let count = (e.count > 1).then(|| {
            div()
                .debug_selector(|| "toast-count".into())
                .flex_none()
                .min_w(px(18.))
                .px(px(6.))
                .rounded(t.radius.sm)
                .bg(c.bg_tertiary)
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .font_weight(FontWeight::SEMIBOLD)
                .text_center()
                .child(e.count.to_string())
        });
        let actions = e.toast.actions.iter().enumerate().map(|(n, (label, run))| {
            let (label, run) = (label.clone(), Rc::clone(run));
            let me = cx.weak_entity();
            let selector = if n == 0 {
                "toast-action"
            } else {
                "toast-action-more"
            };
            div()
                .debug_selector(move || selector.into())
                .flex_none()
                .child(
                    Button::resolved((selector, id.0), ButtonKind::Secondary, label)
                        .small()
                        .on_click(move |window, cx| {
                            // Once: a second click finds it fading out.
                            if me
                                .update(cx, |t, cx| t.close(id, window, cx))
                                .unwrap_or(false)
                            {
                                run(window, cx);
                            }
                        }),
                )
        });
        let actions: Vec<_> = actions.collect();
        let close = (e.toast.is_sticky() || e.toast.closable).then(|| {
            let me = cx.weak_entity();
            div()
                .debug_selector(|| "toast-close".into())
                .flex_none()
                .child(
                    Button::icon(
                        ("toast-close", id.0),
                        IconName::X,
                        Text::new(Key::ToastDismiss),
                    )
                    .small()
                    .on_click(move |window, cx| {
                        drop(me.update(cx, |t, cx| t.close(id, window, cx)));
                    }),
                )
        });
        let leaving = e.leaving;
        div()
            .id(("toast", id.0))
            .debug_selector(|| "toast".into())
            .track_focus(&e.focus)
            // The buttons work without taking the keyboard from the message
            // being written.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            // Writing under a resting pointer does not let the toast go.
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.hover(id, *hovered, cx);
            }))
            .occlude()
            .w(width)
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .py(px(11.))
            .rounded(t.radius.md)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(if e.focused {
                c.focus_ring
            } else {
                c.border_strong
            })
            .shadow_lg()
            .text_size(t.text.md)
            .line_height(relative(1.4))
            .text_color(c.text_normal)
            .child(
                div()
                    .flex_none()
                    .text_size(px(18.))
                    .text_color(tint)
                    .child(icon(glyph)),
            )
            .child(text)
            .children(count)
            .children(actions)
            .children(close)
            .with_animation(
                (if leaving { "toast-out" } else { "toast-in" }, id.0),
                Animation::new(FADE),
                move |d, at| d.opacity(if leaving { 1. - at } else { at }),
            )
            .into_any_element()
    }
}

/// The stack's width, and where its bottom right corner sits.
fn place(marks: Marks, window: Size<Pixels>) -> (Pixels, Point<Pixels>) {
    let width = WIDTH.min(window.width - MARGIN * 2.).max(px(0.));
    let floor = marks.bar.map_or(window.height, |bar| bar.top());
    // Beside the DM popup, so its message box stays free; over it only when
    // the window has no room left of it.
    let right = marks
        .popup
        .map(|popup| popup.left() - GAP)
        .filter(|right| *right - width >= MARGIN)
        .unwrap_or(window.width - MARGIN);
    (width, gpui::point(right, floor - MARGIN))
}

impl Render for Toasts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_window(window, cx);
        self.follow_focus(window, cx);
        let me = cx.weak_entity();
        let pointer = me.clone();
        // Laid out while the frame is placed, after the content under it: by
        // then this frame's marks are in. Deferred: a video over the whole
        // screen is too, and the toasts come after it.
        let layer = canvas(
            move |_, window, cx| {
                me.update(cx, |this, cx| {
                    let marks = std::mem::take(&mut this.marks);
                    if this.entries.is_empty() {
                        return None;
                    }
                    let mut viewport = window.viewport_size();
                    viewport.height -= this.floor;
                    let (width, at) = place(marks, viewport);
                    let cards: Vec<_> = this
                        .entries
                        .iter()
                        .map(|e| this.card(e, width, cx))
                        .collect();
                    Some((width, at, cards))
                })
                .ok()
                .flatten()
                .map(|(width, at, cards)| {
                    let mut stack = div()
                        .w(width)
                        .flex()
                        .flex_col()
                        .gap(GAP)
                        .children(cards)
                        .into_any_element();
                    let size = stack.layout_as_root(
                        gpui::size(AvailableSpace::Definite(width), AvailableSpace::MaxContent),
                        window,
                        cx,
                    );
                    let origin = gpui::point(at.x - width, (at.y - size.height).max(MARGIN));
                    stack.prepaint_at(origin, window, cx);
                    stack
                })
            },
            move |_, stack, window, cx| {
                let (moved, left) = (pointer.clone(), pointer);
                window.on_mouse_event(move |_: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |t, cx| t.pointer(true, cx)).ok();
                    }
                });
                window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        left.update(cx, |t, cx| t.pointer(false, cx)).ok();
                    }
                });
                if let Some(mut stack) = stack {
                    stack.paint(window, cx);
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full();
        deferred(layer)
    }
}

/// Marks the element it is put in as the bottom bar: the toasts sit above
/// it in this frame.
pub fn above_here() -> impl IntoElement {
    mark(|marks, bounds| marks.bar = Some(bounds))
}

/// Marks the element it is put in as the DM popup: the toasts sit beside it
/// in this frame.
pub fn beside_here() -> impl IntoElement {
    mark(|marks, bounds| marks.popup = Some(bounds))
}

fn mark(set: fn(&mut Marks, Bounds<Pixels>)) -> impl IntoElement {
    canvas(
        move |bounds, _, cx| {
            if let Some(toasts) = Toasts::global(cx) {
                toasts.update(cx, |t, _| set(&mut t.marks, bounds));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
    .size_full()
}
