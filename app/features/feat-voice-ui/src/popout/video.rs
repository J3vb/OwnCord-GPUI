//! One video in a window of its own.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, black, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{VideoKind, VideoSource, VideoState};
use owncord_ui::chrome::{TopBarControl as _, request_client_decorations, window_frame};
use owncord_ui::components::live_badge;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, Text, Theme};
use owncord_viewmodel::ViewModels;

use super::keys::{let_keys_go, voice_keys};
use super::{POP_OUT_CONTEXT, Press, movable, on_tab};
use crate::actions::CallActions;
use crate::key_bindings::ToggleFullScreen;
use crate::music::Music;
use crate::people::shared_volumes::Volume;
use crate::view::call_view::CONTROLS_IDLE;
use crate::view::plate::shown_name;
use crate::view::surface::{Shape, Surface, open_source};
use crate::view::watching::{chips, ended_cover, stream, volume_strip};
use crate::{Own, Pickers};

/// One video in a window of its own: only the picture, and its buttons while
/// the pointer moves on it or the keyboard is on them.
pub struct PopOut {
    models: Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    source: VideoSource,
    surface: Entity<Surface>,
    /// The screen share key works here too.
    pickers: Entity<Pickers>,
    title: gpui::SharedString,
    controls: bool,
    /// The keyboard is on one of the buttons.
    keyed: bool,
    idle: Option<Task<()>>,
    press: Press,
    music: Entity<Music>,
    /// How loud the shared screen plays; `None` for a camera and the user's
    /// own.
    volume: Option<Volume>,
    /// It stays over other windows; `None` where that is not possible.
    above: Option<bool>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl PopOut {
    pub(super) fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        source: VideoSource,
        own: Own,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        request_client_decorations(window);
        let pickers = Pickers::new(&own, window, cx);
        let Own { shares, music, .. } = own;
        let grid = models.read(cx).call_grid.clone();
        // The window closes with the call, so the session is this one's.
        let session = grid.read(cx).place().map(|p| p.0);
        let view = match session {
            Some(session) => actions.videos().open(session, source),
            None => actions.videos().preview(),
        };
        let screen = source.kind == VideoKind::Screen;
        let own = grid.read(cx).own(source);
        let sent = (&actions, shares.downgrade());
        let surface = open_source(view, source, &models, sent, window, cx);
        let shapes = grid.clone();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        surface.update(cx, |s, cx| {
            s.allow_zoom(screen, focus.clone(), cx);
            if screen {
                s.count(cx);
            }
        });
        let volume = (screen && !own).then(|| Volume::new(&music, stream(source.user), window, cx));
        let above = actions.can_keep_above(window).then_some(false);
        let keys = let_keys_go(&actions, window, cx);
        let mut this = Self {
            _subscriptions: vec![
                keys,
                on_tab(window, cx, |this, cx| this.pointer_moved(cx)),
                cx.observe_in(&music, window, |this, music, window, cx| {
                    if let Some(volume) = &this.volume {
                        volume.follow(&music, window, cx);
                        cx.notify();
                    }
                }),
                cx.observe_in(&grid, window, |this, _, window, cx| {
                    this.name_window(window, cx);
                    cx.notify();
                }),
                cx.observe(&surface, |_, _, cx| cx.notify()),
                cx.subscribe(&surface, move |_, _, shape: &Shape, cx| {
                    shapes.update(cx, |g, cx| {
                        if g.set_shape(source, shape.0, shape.1) {
                            cx.notify();
                        }
                    });
                }),
            ],
            models,
            actions,
            source,
            surface,
            pickers,
            title: Default::default(),
            controls: false,
            keyed: false,
            idle: None,
            press: Press::default(),
            music,
            volume,
            above,
            focus,
        };
        this.name_window(window, cx);
        this
    }

    fn name_window(&mut self, window: &mut Window, cx: &App) {
        let grid = self.models.read(cx).call_grid.read(cx);
        let title = Text::new(Key::CallWindowTitle)
            .arg(
                "name",
                shown_name(grid.person(self.source.user).or(grid.ended(self.source))),
            )
            .resolve();
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
    }

    /// Whether the buttons show.
    pub fn controls_shown(&self) -> bool {
        self.controls
    }

    fn pointer_moved(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.controls, true) {
            cx.notify();
        }
        self.idle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CONTROLS_IDLE).await;
            this.update(cx, |this, cx| {
                // The volume is being moved.
                if cx.has_active_drag() {
                    this.pointer_moved(cx);
                    return;
                }
                this.controls = false;
                cx.notify();
            })
            .ok();
        }));
    }

    fn pointer_left(&mut self, cx: &mut Context<Self>) {
        // Moving the volume goes on outside the window.
        if cx.has_active_drag() {
            return;
        }
        self.idle = None;
        if std::mem::replace(&mut self.controls, false) {
            cx.notify();
        }
    }

    /// The name on the left, the window's buttons on the right.
    fn header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let grid = self.models.read(cx).call_grid.read(cx);
        let ended = grid.ended(self.source);
        let name = shown_name(grid.person(self.source.user).or(ended));
        let live = self.source.kind == VideoKind::Screen && ended.is_none();
        let full = window.is_fullscreen();
        let (glyph, label) = if full {
            (IconName::Minimize, Key::CallMenuExitFullScreen)
        } else {
            (IconName::Maximize, Key::CallMenuFullScreen)
        };
        let me = cx.entity().downgrade();
        let shade = linear_gradient(
            180.,
            linear_color_stop(black().opacity(0.75), 0.),
            linear_color_stop(black().opacity(0.), 1.),
        );
        div()
            .debug_selector(|| "pop-out-header".into())
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(56.))
            .bg(shade)
            .px(px(10.))
            .pt(px(8.))
            .flex()
            .items_start()
            .gap(px(6.))
            .text_size(t.text.md)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(gpui::white())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(24.))
                    .child(div().min_w_0().truncate().child(name))
                    .when(live, |d| {
                        let chips = chips(grid, self.source, Some(&self.surface), cx);
                        d.child(live_badge(cx)).child(chips)
                    }),
            )
            .when_some(self.above.filter(|_| !full), |d, above| {
                let (glyph, label) = if above {
                    (IconName::PinOff, Key::CallKeepAboveOff)
                } else {
                    (IconName::Pin, Key::CallKeepAbove)
                };
                d.child(button(
                    "pop-out-above",
                    glyph,
                    label,
                    cx,
                    move |window, cx| {
                        me.update(cx, |v, cx| {
                            if v.actions.keep_above(window, !above) {
                                v.above = Some(!above);
                                cx.notify();
                            }
                        })
                        .ok();
                    },
                ))
            })
            .child(button("pop-out-full", glyph, label, cx, |window, _| {
                window.toggle_fullscreen();
            }))
            .child(button(
                "pop-out-close",
                IconName::X,
                Key::CallCloseWindow,
                cx,
                |window, _| window.remove_window(),
            ))
    }
}

/// A button over the picture.
fn button(
    id: &'static str,
    glyph: IconName,
    label: Key,
    cx: &App,
    f: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .debug_selector(move || id.into())
        .flex_none()
        .top_bar_control()
        .child(
            Button::icon(id, glyph, Text::new(label))
                .small()
                .on_dark(cx)
                .on_click(f),
        )
        .into_any_element()
}

impl Render for PopOut {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        // They would go from under the keyboard with the pointer.
        self.keyed = (self.keyed || window.last_input_was_keyboard())
            && !self.focus.is_focused(window)
            && self.focus.contains_focused(window, cx);
        let controls = self.controls || self.keyed || self.surface.read(cx).info_open(cx);
        let header = controls.then(|| self.header(window, cx));
        let ended = ended_cover(self.models.read(cx).call_grid.read(cx), self.source, cx);
        let volume = (self.volume.as_ref().filter(|_| controls && ended.is_none()))
            .map(|v| volume_strip(v.pill(&self.music, cx), 6., cx));
        let refused = self.surface.read(cx).state() == VideoState::Refused;
        let picture = div()
            .id("pop-out")
            .debug_selector(|| "pop-out".into())
            .key_context(POP_OUT_CONTEXT)
            .track_focus(&self.focus)
            .on_action(|_: &ToggleFullScreen, window, _| window.toggle_fullscreen())
            .on_key_down(|ev, window, cx| {
                if ev.keystroke.key == "escape" && window.is_fullscreen() {
                    window.toggle_fullscreen();
                    cx.stop_propagation();
                }
            })
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                if ev.click_count() == 2 && !this.surface.read(cx).dragged() {
                    window.toggle_fullscreen();
                }
            }))
            .on_mouse_move(cx.listener(|this, _, _, cx| this.pointer_moved(cx)))
            .on_hover(cx.listener(|this, on: &bool, window, cx| {
                // A key ends a hover too.
                if !*on && !window.last_input_was_keyboard() {
                    this.pointer_left(cx);
                }
            }))
            .relative()
            .size_full()
            .bg(black())
            .child(self.surface.clone())
            .when(refused, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .p(t.space.s4)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_center()
                        .text_size(t.text.sm)
                        .text_color(gpui::white())
                        .child(Text::new(Key::CallRefused).resolve()),
                )
            })
            .children(ended)
            .children(header)
            .children(volume);
        // A zoomed picture moves in its window.
        let picture = if self.surface.read(cx).zoomed() {
            picture
        } else {
            movable(picture, &self.actions, &self.press)
        };
        let content = div()
            .relative()
            .size_full()
            .child(picture)
            .child(self.pickers.clone());
        window_frame().child(voice_keys(content, &self.actions))
    }
}
