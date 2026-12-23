// Modified for OwnCord-GPUI: this file is ours (patches/README.md).
//! Composites web views beneath a window's GPUI content.
//!
//! A native view is a WebView2 composition controller. It draws into a visual
//! of a second composition target of the window, which lies behind the target
//! GPUI presents to, and shows through where the renderer erases GPUI's
//! content. The web view has no window of its own over ours, so GPUI's hit test
//! decides what the mouse reaches, and this forwards it.
//!
//! Two things differ from macOS. A view never takes keyboard input: focus goes
//! back to the window when it asks for it. Scrolling over a view stays with
//! the window's content.

use std::{
    any::Any,
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::NonNull,
    rc::Rc,
};

use anyhow::{Context as _, Result};
use gpui::{Bounds, Hsla, NativeViewId, Rgba, ScaledPixels, Scene, WindowBackgroundAppearance};
use gpui_util::ResultExt as _;
use webview2_com::{
    CursorChangedEventHandler, FocusChangedEventHandler, Microsoft::Web::WebView2::Win32::*,
};
use windows::{
    System::DispatcherQueueController,
    UI::{
        Color,
        Composition::{
            CompositionColorBrush, Compositor, ContainerVisual, Desktop::DesktopWindowTarget,
        },
    },
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        System::{
            SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON},
            WinRT::{
                Composition::ICompositorDesktopInterop, CreateDispatcherQueueController,
                DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
            },
        },
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
    },
    core::{IUnknown, Interface as _},
};
use windows_numerics::{Vector2, Vector3};

use crate::{HiLoWord as _, WindowsWindowInner, logical_point};

/// The web views attached to a window.
pub(crate) struct NativeViews {
    hwnd: HWND,
    /// The window is minimized or hidden, which hides every view in it.
    hidden: Cell<bool>,
    state: RefCell<State>,
}

#[derive(Default)]
struct State {
    /// The target the views draw into, from the first view attached until the
    /// first frame after the last one has gone.
    composition: Option<Composition>,
    views: Vec<AttachedView>,
    /// The view the pointer is over.
    hovered: Option<NativeViewId>,
    /// The view a mouse button was pressed in, which hears the mouse until the
    /// release wherever the pointer is.
    pressed: Option<NativeViewId>,
}

struct Composition {
    compositor: Compositor,
    /// Holds every view, in front of the background.
    views: ContainerVisual,
    /// What shows where a view has not caught up with its element, which would
    /// otherwise be whatever is behind the window.
    background: CompositionColorBrush,
    _target: DesktopWindowTarget,
    /// The compositor needs a dispatcher queue on its thread.
    _queue: Option<DispatcherQueueController>,
}

struct AttachedView {
    id: NativeViewId,
    web: WebView,
    /// Clips the view to its element's content mask.
    container: ContainerVisual,
    visual: ContainerVisual,
    /// Where the view was last placed, or `None` while it is hidden.
    placement: Option<Placement>,
}

#[derive(Clone)]
struct WebView {
    composition: ICoreWebView2CompositionController,
    controller: ICoreWebView2Controller,
    cursor_changed: i64,
    got_focus: i64,
}

/// Where a view is shown, in device pixels from the window's top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    /// The whole view.
    view: RECT,
    /// The part of it that is visible.
    visible: RECT,
}

impl Placement {
    /// `None` if the clip leaves none of the view visible.
    fn new(bounds: Bounds<ScaledPixels>, content_mask: Bounds<ScaledPixels>) -> Option<Self> {
        let rect = |bounds: Bounds<ScaledPixels>| RECT {
            left: f64::from(bounds.left()).round() as i32,
            top: f64::from(bounds.top()).round() as i32,
            right: f64::from(bounds.right()).round() as i32,
            bottom: f64::from(bounds.bottom()).round() as i32,
        };
        let visible = rect(bounds.intersect(&content_mask));
        (visible.right > visible.left && visible.bottom > visible.top).then(|| Self {
            view: rect(bounds),
            visible,
        })
    }
}

fn size(rect: RECT) -> Vector2 {
    Vector2 {
        X: (rect.right - rect.left) as f32,
        Y: (rect.bottom - rect.top) as f32,
    }
}

impl Composition {
    fn new(hwnd: HWND) -> Result<Self> {
        let options = DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        };
        // Fails when the thread already has a queue, which serves as well.
        // SAFETY: `options` is filled in, and its size is set.
        let queue = unsafe { CreateDispatcherQueueController(options) }.ok();
        let compositor = Compositor::new().context("creating a compositor")?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        // Not topmost: GPUI presents to the window's topmost target.
        // SAFETY: `hwnd` is a live window of this thread.
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false) }
            .context("creating a composition target")?;
        let fill = Vector2 { X: 1., Y: 1. };
        let root = compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(fill)?;
        let background = compositor.CreateColorBrush()?;
        let backdrop = compositor.CreateSpriteVisual()?;
        backdrop.SetRelativeSizeAdjustment(fill)?;
        backdrop.SetBrush(&background)?;
        let views = compositor.CreateContainerVisual()?;
        views.SetRelativeSizeAdjustment(fill)?;
        root.Children()?.InsertAtTop(&backdrop)?;
        root.Children()?.InsertAtTop(&views)?;
        target.SetRoot(&root)?;
        Ok(Self {
            compositor,
            views,
            background,
            _target: target,
            _queue: queue,
        })
    }
}

impl WebView {
    fn place(&self, placement: Option<Placement>, hidden: bool) {
        // SAFETY: live interfaces, used on the thread that made them.
        unsafe {
            if let Some(placement) = placement {
                self.controller.SetBounds(placement.view).log_err();
            }
            let shown = placement.is_some() && !hidden;
            self.controller.SetIsVisible(shown).log_err();
        }
    }

    /// Forwards a mouse event at `point`, in device pixels from the view's
    /// top left.
    fn send_mouse(&self, kind: COREWEBVIEW2_MOUSE_EVENT_KIND, keys: WPARAM, point: POINT) {
        // The virtual keys are the `MK_` flags of the window message.
        let keys = COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS(keys.loword() as i32);
        // SAFETY: a live interface, used on the thread that made it.
        unsafe { self.composition.SendMouseInput(kind, keys, 0, point) }.log_err();
    }

    fn show_cursor(&self) -> Option<()> {
        let mut cursor = HCURSOR::default();
        // SAFETY: a live interface, and `cursor` outlives the call.
        unsafe { self.composition.Cursor(&mut cursor) }.log_err()?;
        // SAFETY: the web view keeps the cursor it returned alive.
        unsafe { SetCursor(Some(cursor)) };
        Some(())
    }
}

struct Attachment {
    window: std::rc::Weak<WindowsWindowInner>,
    id: NativeViewId,
}

impl Drop for Attachment {
    fn drop(&mut self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let attached = {
            let mut state = window.state.native_views.state.borrow_mut();
            state.hovered = state.hovered.filter(|id| *id != self.id);
            state.pressed = state.pressed.filter(|id| *id != self.id);
            let Some(index) = state.views.iter().position(|view| view.id == self.id) else {
                return;
            };
            let attached = state.views.remove(index);
            if let Some(composition) = &state.composition
                && let Some(children) = composition.views.Children().log_err()
            {
                children.Remove(&attached.container).log_err();
            }
            attached
        };
        let web = attached.web;
        // The view may already be closed, and then has nothing left to undo.
        // SAFETY: live interfaces, used on the thread that made them: a
        // `gpui::NativeView` is not `Send`.
        unsafe {
            web.composition
                .remove_CursorChanged(web.cursor_changed)
                .ok();
            web.controller.remove_GotFocus(web.got_focus).ok();
            web.composition.SetRootVisualTarget(None::<&IUnknown>).ok();
        }
    }
}

/// Attaches the web view `view` to the window, hidden until a scene shows it.
///
/// # Safety
///
/// `view` must point to a live COM object of this thread.
pub(crate) unsafe fn attach(
    window: &Rc<WindowsWindowInner>,
    id: NativeViewId,
    view: NonNull<c_void>,
) -> Result<Box<dyn Any>> {
    let view = view.as_ptr();
    // SAFETY: the caller guarantees a live COM object.
    let view = unsafe { IUnknown::from_raw_borrowed(&view) }.context("no view")?;
    let composition: ICoreWebView2CompositionController = view
        .cast()
        .context("a native view is a WebView2 composition controller")?;
    let controller: ICoreWebView2Controller = composition.cast()?;

    let views = &window.state.native_views;
    let (container, visual) = {
        let mut state = views.state.borrow_mut();
        if state.composition.is_none() {
            state.composition = Some(Composition::new(views.hwnd)?);
        }
        let target = state.composition.as_ref().context("no composition")?;
        let container = target.compositor.CreateContainerVisual()?;
        // An inset clip without insets clips to the visual's own size.
        container.SetClip(&target.compositor.CreateInsetClip()?)?;
        let visual = target.compositor.CreateContainerVisual()?;
        container.Children()?.InsertAtTop(&visual)?;
        target.views.Children()?.InsertAtTop(&container)?;
        (container, visual)
    };

    let mut cursor_changed = 0;
    let mut got_focus = 0;
    let cursor_window = Rc::downgrade(window);
    let on_cursor = CursorChangedEventHandler::create(Box::new(move |_, _| {
        if let Some(window) = cursor_window.upgrade() {
            window.state.native_views.show_cursor_of(id);
        }
        Ok(())
    }));
    let hwnd = views.hwnd;
    let on_focus = FocusChangedEventHandler::create(Box::new(move |_, _| {
        // SAFETY: a window of this thread; one that is gone is an error.
        unsafe { SetFocus(Some(hwnd)) }.log_err();
        Ok(())
    }));
    // SAFETY: live interfaces, used on the thread that made them.
    unsafe {
        controller.SetIsVisible(false)?;
        composition.SetRootVisualTarget(&visual)?;
        composition.add_CursorChanged(&on_cursor, &mut cursor_changed)?;
        controller.add_GotFocus(&on_focus, &mut got_focus)?;
    }
    views.state.borrow_mut().views.push(AttachedView {
        id,
        web: WebView {
            composition,
            controller,
            cursor_changed,
            got_focus,
        },
        container,
        visual,
        placement: None,
    });
    Ok(Box::new(Attachment {
        window: Rc::downgrade(window),
        id,
    }))
}

impl NativeViews {
    pub(crate) fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            hidden: Cell::new(false),
            state: RefCell::default(),
        }
    }

    fn is_empty(&self) -> bool {
        self.state.borrow().views.is_empty()
    }

    /// The view with this id, for calls that may come back into the window and
    /// so must not hold the state.
    fn web(&self, id: NativeViewId) -> Option<(WebView, POINT)> {
        let state = self.state.borrow();
        let view = state.views.iter().find(|view| view.id == id)?;
        let Placement { view: rect, .. } = view.placement?;
        let origin = POINT {
            x: rect.left,
            y: rect.top,
        };
        Some((view.web.clone(), origin))
    }

    /// Moves, shows and hides the views as `scene` has them. Call before the
    /// scene is presented.
    pub(crate) fn place(&self, scene: &Scene, appearance: WindowBackgroundAppearance) {
        if self.is_empty() {
            return;
        }
        let mut moved = Vec::new();
        {
            let mut state = self.state.borrow_mut();
            for view in &mut state.views {
                let placement = scene
                    .native_views
                    .iter()
                    .find(|painted| painted.id == view.id)
                    .and_then(|painted| {
                        Placement::new(painted.bounds, painted.content_mask.bounds)
                    });
                if placement != view.placement {
                    view.placement = placement;
                    view.move_visuals(placement).log_err();
                    moved.push((view.web.clone(), placement));
                }
            }
            if let (Some(composition), Some(painted)) =
                (&state.composition, scene.native_views.last())
            {
                let color = backdrop(painted.background, appearance);
                composition.background.SetColor(color).log_err();
            }
        }
        for (web, placement) in moved {
            web.place(placement, self.hidden.get());
        }
    }

    /// Tells the views whether the window can be seen. Without a frame drawn
    /// they would go on as if it could.
    pub(crate) fn window_shown(&self, shown: bool) {
        if self.hidden.replace(!shown) != shown {
            return;
        }
        let state = self.state.borrow();
        let views = state.views.iter();
        let views: Vec<_> = views.map(|v| (v.web.clone(), v.placement)).collect();
        drop(state);
        for (web, placement) in views {
            web.place(placement, !shown);
        }
    }

    /// Gives up the composition once a frame without views has replaced the
    /// last one that had an opening for them.
    pub(crate) fn release_unused(&self) {
        let unused = {
            let mut state = self.state.borrow_mut();
            state.views.is_empty().then(|| state.composition.take())
        };
        drop(unused);
    }

    fn show_cursor_of(&self, id: NativeViewId) {
        if self.state.borrow().hovered == Some(id)
            && let Some((web, _)) = self.web(id)
        {
            web.show_cursor();
        }
    }

    fn send_mouse(
        &self,
        id: NativeViewId,
        kind: COREWEBVIEW2_MOUSE_EVENT_KIND,
        keys: WPARAM,
        point: POINT,
    ) {
        if let Some((web, origin)) = self.web(id) {
            let point = POINT {
                x: point.x - origin.x,
                y: point.y - origin.y,
            };
            web.send_mouse(kind, keys, point);
        }
    }

    /// Notes the view under the pointer and tells the one it left. Returns
    /// whether that changed.
    fn hover(&self, id: Option<NativeViewId>) -> bool {
        let before = std::mem::replace(&mut self.state.borrow_mut().hovered, id);
        if before == id {
            return false;
        }
        if let Some((web, _)) = before.and_then(|before| self.web(before)) {
            web.send_mouse(
                COREWEBVIEW2_MOUSE_EVENT_KIND_LEAVE,
                WPARAM(0),
                POINT::default(),
            );
        }
        true
    }

    fn moved(&self) {
        let views: Vec<_> = self
            .state
            .borrow()
            .views
            .iter()
            .map(|view| view.web.clone())
            .collect();
        for web in views {
            // SAFETY: a live interface, used on the thread that made it.
            unsafe { web.controller.NotifyParentWindowPositionChanged() }.log_err();
        }
    }
}

impl AttachedView {
    fn move_visuals(&self, placement: Option<Placement>) -> windows::core::Result<()> {
        self.container.SetIsVisible(placement.is_some())?;
        let Some(Placement { view, visible }) = placement else {
            return Ok(());
        };
        self.container.SetOffset(Vector3 {
            X: visible.left as f32,
            Y: visible.top as f32,
            Z: 0.,
        })?;
        self.container.SetSize(size(visible))?;
        self.visual.SetOffset(Vector3 {
            X: (view.left - visible.left) as f32,
            Y: (view.top - visible.top) as f32,
            Z: 0.,
        })?;
        self.visual.SetSize(size(view))
    }
}

/// Black unless the scene asks for a color. The background of a transparent
/// or blurred window is meant to show through, so it gets none.
fn backdrop(color: Hsla, appearance: WindowBackgroundAppearance) -> Color {
    if appearance != WindowBackgroundAppearance::Opaque {
        return Color::default();
    }
    let Rgba { r, g, b, .. } = Rgba::from(color);
    let byte = |value: f32| (value * color.a * 255.).round() as u8;
    Color {
        A: 255,
        R: byte(r),
        G: byte(g),
        B: byte(b),
    }
}

impl WindowsWindowInner {
    /// Gives a mouse message over a native view to the view. `None` leaves the
    /// message to the window.
    pub(crate) fn handle_native_view_msg(
        &self,
        handle: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<isize> {
        let views = &self.state.native_views;
        if views.is_empty() {
            return None;
        }
        let point = POINT {
            x: lparam.signed_loword() as i32,
            y: lparam.signed_hiword() as i32,
        };
        let pressed = views.state.borrow().pressed;
        match msg {
            WM_MOVE => views.moved(),
            WM_MOUSELEAVE => {
                views.hover(None);
            }
            WM_CAPTURECHANGED => views.state.borrow_mut().pressed = None,
            WM_SETCURSOR if lparam.loword() as u32 == HTCLIENT => {
                let hovered = views.state.borrow().hovered?;
                let (web, _) = views.web(hovered)?;
                web.show_cursor()?;
                return Some(1);
            }
            WM_MOUSEMOVE => {
                if let Some(id) = pressed {
                    views.send_mouse(id, COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE, wparam, point);
                    return Some(0);
                }
                let buttons = MK_LBUTTON | MK_MBUTTON | MK_RBUTTON;
                // A drag that began in the window's content stays there.
                let dragging = wparam.loword() as u32 & buttons.0 != 0;
                let id = (!dragging)
                    .then(|| self.hit_test_native_view(point))
                    .flatten();
                let entered = views.hover(id);
                views.send_mouse(id?, COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE, wparam, point);
                // The window hears the first move over the view, which ends the
                // hover of what the pointer came from.
                return (!entered).then_some(0);
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                let (button, kind) = match msg {
                    WM_LBUTTONDOWN => (
                        gpui::MouseButton::Left,
                        COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN,
                    ),
                    WM_RBUTTONDOWN => (
                        gpui::MouseButton::Right,
                        COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_DOWN,
                    ),
                    _ => (
                        gpui::MouseButton::Middle,
                        COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_DOWN,
                    ),
                };
                let id = self.hit_test_native_view(point)?;
                // The window hears the press first, as one outside every
                // element, and keeps it by handling it.
                let handled = self.handle_mouse_down_msg(handle, button, lparam);
                if handled == Some(0) {
                    return handled;
                }
                views.state.borrow_mut().pressed = Some(id);
                views.hover(Some(id));
                let clicks = self.state.click_state.current_count.get();
                let kind = if msg == WM_LBUTTONDOWN && clicks % 2 == 0 {
                    COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOUBLE_CLICK
                } else {
                    kind
                };
                views.send_mouse(id, kind, wparam, point);
                return Some(0);
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                let kind = match msg {
                    WM_LBUTTONUP => COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_UP,
                    WM_RBUTTONUP => COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_UP,
                    _ => COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_UP,
                };
                // The window was told of the press and is owed the release,
                // which also gives up the mouse capture and so ends `pressed`.
                views.send_mouse(pressed?, kind, wparam, point);
            }
            _ => {}
        }
        None
    }

    fn hit_test_native_view(&self, point: POINT) -> Option<NativeViewId> {
        let position = logical_point(
            point.x as f32,
            point.y as f32,
            self.state.scale_factor.get(),
        );
        let mut callback = self.state.callbacks.hit_test_native_view.take()?;
        let id = callback(position);
        self.state
            .callbacks
            .hit_test_native_view
            .set(Some(callback));
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height))).scale(1.)
    }

    #[test]
    fn a_view_is_clipped_to_its_content_mask() {
        let placement = Placement::new(bounds(10., -40., 320., 180.), bounds(0., 0., 800., 600.));
        assert_eq!(
            placement,
            Some(Placement {
                view: RECT {
                    left: 10,
                    top: -40,
                    right: 330,
                    bottom: 140
                },
                visible: RECT {
                    left: 10,
                    top: 0,
                    right: 330,
                    bottom: 140
                },
            })
        );
    }

    #[test]
    fn a_view_scrolled_out_is_hidden() {
        let mask = bounds(0., 0., 800., 600.);
        assert_eq!(Placement::new(bounds(10., -180., 320., 180.), mask), None);
        assert_eq!(Placement::new(bounds(10., 600., 320., 180.), mask), None);
    }
}
