//! The camera preview (UI-72): the user always sees their picture first,
//! picks the camera, and shows it to the call with "Turn on camera".

mod cameras;

pub(crate) use cameras::camera_arrow;

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Window, WindowId, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{
    CameraProblem, ChannelId, DeviceInfo, SessionId, VideoState, VideoViews,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, MenuSide, Text, Theme, UserText};
use owncord_viewmodel::{CallExtra, ViewModels};

use crate::actions::CallActions;
use crate::follow::camera_on;
use crate::view::focus::Back;
use crate::view::surface::{Surface, Unseen, open_own};

/// Which button opened the preview: it shows above that one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreviewPlace {
    /// The voice panel's, in the sidebar.
    Panel,
    /// The call view's, in the main window.
    CallView,
    /// The call view's, in the call's own window.
    CallWindow,
    /// None: the tiles in the panel of a DM's call, whose camera button is
    /// that of the voice panel.
    DmPanel,
}

/// The preview while it shows.
struct Open {
    place: PreviewPlace,
    /// The call it was opened for: the camera goes to no other one.
    call: Option<(SessionId, ChannelId)>,
    surface: Entity<Surface>,
    /// What had the focus before.
    back: Back,
    _subscriptions: [Subscription; 2],
}

/// The preview.
pub struct CameraPreview {
    models: Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    open: Option<Open>,
    /// The window of each place that was built.
    windows: HashMap<PreviewPlace, AnyWindowHandle>,
    cameras: Vec<DeviceInfo>,
    /// A call was held at the last change.
    held: bool,
    /// The camera was on then.
    on: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// The words for why there is no camera.
pub fn problem_text(problem: CameraProblem) -> Text {
    Text::new(problem_key(problem, cfg!(target_os = "linux")))
}

/// On Linux the parts are packages, which the user can install.
fn problem_key(problem: CameraProblem, linux: bool) -> Key {
    match problem {
        CameraProblem::NoCamera => Key::CameraNoCamera,
        CameraProblem::Denied => Key::CameraDenied,
        CameraProblem::Busy => Key::CameraBusy,
        CameraProblem::Unsupported if linux => Key::CameraUnsupportedLinux,
        CameraProblem::Unsupported => Key::CameraUnsupported,
        CameraProblem::Stopped => Key::CameraStopped,
        CameraProblem::NotAllowed => Key::CameraNotAllowed,
        CameraProblem::NotSent => Key::CameraNotSent,
        _ => Key::CameraFailed,
    }
}

impl CameraPreview {
    /// A closed preview.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (voice, navigator) = (m.voice.clone(), m.navigator.clone());
        let me = cx.weak_entity();
        let subs = vec![
            cx.observe(&navigator, |this: &mut Self, _, cx| {
                if this.place().is_some_and(|p| this.covered(p, cx)) {
                    this.close(cx);
                }
            }),
            cx.observe(&voice, |this: &mut Self, voice, cx| {
                // No call to show the camera to, another one, or it is on
                // already.
                let voice = voice.read(cx);
                let (held, call) = (voice.held(), voice.place());
                let moved = this.open.as_ref().is_some_and(|o| o.call != call);
                let on = camera_on(&this.models, cx);
                if !held || moved || on {
                    this.close(cx);
                }
                let joined = !std::mem::replace(&mut this.held, held) && held;
                let started = !std::mem::replace(&mut this.on, on) && on;
                if joined || started {
                    this.reload_cameras(cx);
                }
            }),
            cx.on_window_closed(move |cx, window| {
                me.update(cx, |this, cx| this.window_closed(window, cx))
                    .ok();
            }),
        ];
        Self {
            models,
            actions,
            open: None,
            windows: HashMap::new(),
            cameras: Vec::new(),
            held: false,
            on: false,
            focus: cx.focus_handle(),
            _subscriptions: subs,
        }
    }

    /// Where the preview shows, while it is open.
    pub fn place(&self) -> Option<PreviewPlace> {
        self.open.as_ref().map(|o| o.place)
    }

    /// Whether the settings lie over `place`: a camera must not go on, or
    /// stay on, where its picture cannot be seen.
    fn covered(&self, place: PreviewPlace, cx: &App) -> bool {
        let navigator = self.models.read(cx).navigator.read(cx);
        place != PreviewPlace::CallWindow && navigator.settings().is_some()
    }

    /// The preview goes with the window it was in.
    fn window_closed(&mut self, window: WindowId, cx: &mut Context<Self>) {
        self.windows.retain(|_, w| w.window_id() != window);
        let place = self.place();
        if place.is_some_and(|p| !self.windows.contains_key(&p)) {
            self.close(cx);
        }
    }

    /// Whether the user sees their camera now: only then it can be shown
    /// to the call.
    fn seen(&self, cx: &App) -> bool {
        self.open.as_ref().is_some_and(|o| {
            let surface = o.surface.read(cx);
            surface.state() == VideoState::Showing && surface.has_picture()
        })
    }

    /// A camera button is pressed: the camera goes off, or the preview
    /// opens above the button, or closes again.
    pub fn press(&mut self, place: PreviewPlace, cx: &mut Context<Self>) {
        if camera_on(&self.models, cx) {
            self.actions.set_camera(false, cx);
            return;
        }
        if self.place() == Some(place) {
            self.close(cx);
            return;
        }
        let off = (self.models.read(cx).voice.read(cx)).why_off(CallExtra::Camera);
        if off.is_some() || self.covered(place, cx) {
            return;
        }
        let Some(window) = self.windows.get(&place).copied() else {
            return;
        };
        // That window may be the one that handles the press now.
        let me = cx.entity();
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| {
                    me.update(cx, |p, cx| p.show(place, window, cx));
                })
                .ok();
        });
    }

    fn show(&mut self, place: PreviewPlace, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.actions.videos().preview();
        let surface = open_own(view, &self.models, window, cx);
        let corners = Theme::of(cx).radius.md;
        surface.update(cx, |s, _| s.set_corners(corners));
        let back = match self.open.take() {
            Some(open) => open.back.hand_on(&self.focus, window, cx),
            None => Back::take(&self.focus, window, cx),
        };
        self.open = Some(Open {
            place,
            call: self.models.read(cx).voice.read(cx).place(),
            _subscriptions: [
                cx.observe(&surface, |_, _, cx| cx.notify()),
                // Something covers it: it does not come back by itself.
                cx.subscribe(&surface, |this, _, _: &Unseen, cx| this.close(cx)),
            ],
            surface,
            back,
        });
        self.reload_cameras(cx);
        cx.notify();
    }

    /// Closes the preview; the camera goes off with it.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.open.take() {
            open.back.give(&self.focus, cx);
            cx.notify();
        }
    }

    /// The call sees the camera from now on.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if !self.seen(cx) {
            return;
        }
        self.actions.set_camera(true, cx);
        self.close(cx);
    }
}

/// The picture of `surface`, and why there is none (`selector`) until it
/// comes.
fn picture(surface: &Entity<Surface>, selector: &'static str, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let shown = surface.read(cx);
    let problem = match shown.state() {
        VideoState::NoCamera(problem) => Some(problem),
        _ => None,
    };
    let line = match problem {
        Some(problem) => Some(problem_text(problem)),
        None if shown.has_picture() => None,
        None => Some(Text::new(Key::CameraOpening)),
    };
    div()
        .relative()
        .size_full()
        .rounded(t.radius.md)
        .bg(c.bg_tertiary)
        .overflow_hidden()
        .child(surface.clone())
        .when_some(line, |d, line| {
            d.child(
                div()
                    .debug_selector(move || selector.into())
                    .absolute()
                    .inset_0()
                    .p(t.space.s4)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(t.space.s2)
                    .text_center()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .when(problem.is_some(), |d| {
                        d.child(icon(IconName::CameraOff).size(px(24.)))
                    })
                    .child(line.resolve()),
            )
        })
        .into_any_element()
}

/// The user's camera for a look at it outside a call (UI-73): it is on
/// while this lives and is drawn, and nobody else sees it.
pub struct CameraCheck {
    surface: Entity<Surface>,
    _subscription: Subscription,
}

impl CameraCheck {
    /// Opens the camera the settings name.
    pub fn new(
        models: &Entity<ViewModels>,
        videos: &VideoViews,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let surface = open_own(videos.preview(), models, window, cx);
        let corners = Theme::of(cx).radius.md;
        surface.update(cx, |s, _| s.set_corners(corners));
        Self {
            _subscription: cx.observe(&surface, |_, _, cx| cx.notify()),
            surface,
        }
    }
}

impl Render for CameraCheck {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        picture(&self.surface, "camera-check-line", cx)
    }
}

impl Render for CameraPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let panel = div()
            .id("camera-preview")
            .track_focus(&self.focus)
            .occlude();
        let Some(Open { surface, .. }) = &self.open else {
            return panel;
        };
        let usable = self.seen(cx);
        let me = cx.entity().downgrade();
        let (items, cancel, confirm) = (me.clone(), me.clone(), me);
        panel
            .debug_selector(|| "camera-preview".into())
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.close(cx);
                    cx.stop_propagation();
                }
            }))
            .w(px(330.))
            .p(t.space.s2)
            .flex()
            .flex_col()
            .gap(t.space.s2)
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border_strong)
            .shadow_lg()
            .child(
                div()
                    .w_full()
                    .h(px(176.))
                    .child(picture(surface, "camera-preview-line", cx)),
            )
            .child(
                div().debug_selector(|| "camera-pick".into()).child(
                    Button::user(
                        "camera-pick",
                        ButtonKind::Secondary,
                        UserText::new(self.camera_name()),
                    )
                    .full_width()
                    .caret()
                    .with_menu_at(
                        MenuSide::Below,
                        move |cx| {
                            items
                                .read_with(cx, |p, _| p.camera_items())
                                .unwrap_or_default()
                        },
                        |_, _, _| {},
                    ),
                ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(t.space.s2)
                    .child(
                        div().debug_selector(|| "camera-cancel".into()).child(
                            Button::new(
                                "camera-cancel",
                                ButtonKind::Secondary,
                                Text::new(Key::Cancel),
                            )
                            .on_click(move |_, cx| {
                                cancel.update(cx, |p, cx| p.close(cx)).ok();
                            }),
                        ),
                    )
                    .child(
                        div().debug_selector(|| "camera-confirm".into()).child(
                            Button::new(
                                "camera-confirm",
                                ButtonKind::Primary,
                                Text::new(Key::CallCameraConfirm),
                            )
                            .disabled(!usable)
                            .on_click(move |_, cx| {
                                confirm.update(cx, |p, cx| p.confirm(cx)).ok();
                            }),
                        ),
                    ),
            )
    }
}

/// The preview in one of its places: draws it only while it is open there.
pub struct PreviewSlot {
    preview: Entity<CameraPreview>,
    place: PreviewPlace,
    _subscription: Subscription,
}

impl PreviewSlot {
    /// The slot of `place`, in `window`.
    pub fn new(
        preview: Entity<CameraPreview>,
        place: PreviewPlace,
        window: &Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let handle = window.window_handle();
        preview.update(cx, |p, _| p.windows.insert(place, handle));
        cx.new(|cx| Self {
            _subscription: cx.observe(&preview, |_, _, cx| cx.notify()),
            preview,
            place,
        })
    }
}

impl Render for PreviewSlot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let here = self.preview.read(cx).place() == Some(self.place);
        div().children(here.then(|| self.preview.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_linux_the_packages_for_the_camera_are_named() {
        let text = |linux| {
            let key = problem_key(CameraProblem::Unsupported, linux);
            Text::new(key).resolve().to_string()
        };
        for system in ["Ubuntu/Debian", "Fedora", "Arch"] {
            assert!(text(true).contains(system) && !text(false).contains(system));
        }
        assert!(text(true).contains("gst-plugins-good"));
    }
}
