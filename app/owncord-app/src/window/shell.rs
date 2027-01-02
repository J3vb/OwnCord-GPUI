//! The window root: renders the destination of the navigator's route from
//! the registry (section 10.2), inside the window frame. It never names a
//! feature.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyView, Context, Div, Edges, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, StyleRefinement, Styled as _, Subscription, Window, div,
};
use owncord_client::types::SessionId;
use owncord_ui::DestinationRegistry;
use owncord_ui::chrome::window_frame;
use owncord_ui::toast::{self, Toasts};
use owncord_viewmodel::{RouteKind, ViewModels};

use crate::process::metrics;

/// The root view of the main window.
pub struct AppShell {
    models: Entity<ViewModels>,
    registry: Rc<DestinationRegistry>,
    views: HashMap<RouteKind, AnyView>,
    /// Drawn over everything: notices that belong to no screen.
    notices: Rc<[AnyView]>,
    /// The server on screen as last seen.
    shown: Option<SessionId>,
    /// Has the focus while nothing else does: GPUI gives a key press only
    /// to the focused element and what it lies in (G-662).
    rest: FocusHandle,
    /// What had the focus when its view went away (another route): it gets
    /// it back when that view shows again.
    left: Option<FocusHandle>,
    /// Whether the settings window is open.
    settings: bool,
    _subscriptions: Vec<Subscription>,
}

impl AppShell {
    /// A root over `models`, showing what `registry` builds.
    pub fn new(
        models: Entity<ViewModels>,
        registry: Rc<DestinationRegistry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let navigator = models.read(cx).navigator.clone();
        // Activation callbacks report changes only: start from the truth.
        let active = window.is_window_active();
        navigator.update(cx, |n, cx| {
            if n.set_window_focused(active) {
                cx.notify();
            }
        });
        let rest = cx.focus_handle();
        if window.focused(cx).is_none() {
            window.focus(&rest, cx);
        }
        let subs = vec![
            cx.on_focus_lost(window, |this, window, cx| {
                // The settings window keeps the focus itself.
                if this.settings {
                    return;
                }
                let had = window.focused(cx);
                if had.as_ref().is_none_or(|f| !f.is_rendered(window)) {
                    this.left = had;
                    window.focus(&this.rest, cx);
                }
            }),
            cx.observe_in(&navigator, window, |this, navigator, window, cx| {
                let settings = navigator.read(cx).settings().is_some();
                if std::mem::replace(&mut this.settings, settings) != settings {
                    // The parts cached in the view under it know their place
                    // only as of the last draw of that view (G-865).
                    window.refresh();
                }
                let server = navigator.read(cx).session();
                let before = std::mem::replace(&mut this.shown, server);
                if before.is_some() && before != server {
                    // Left the server: what the toasts said was about it,
                    // except in those that were asked to stay.
                    toast::clear(cx);
                }
                cx.notify();
            }),
            // Closed (to the tray, D-42): nothing is being read, whatever
            // the last activation callback said. The next window may have
            // the focus before its views are there.
            cx.on_release(|this: &mut Self, cx| {
                let navigator = this.models.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    if n.window_closed() {
                        cx.notify();
                    }
                });
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                let active = window.is_window_active();
                if !active {
                    crate::voice::shortcuts::window::key_up(None, cx);
                    crate::voice::ring_keys::key_up(None, cx);
                }
                if active {
                    crate::desktop::taskbar::push_badge_from(window, cx);
                }
                let navigator = this.models.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    if n.set_window_focused(active) {
                        cx.notify();
                    }
                });
            }),
        ];
        let shown = navigator.read(cx).session();
        let settings = navigator.read(cx).settings().is_some();
        Self {
            models,
            registry,
            shown,
            views: HashMap::new(),
            notices: Rc::default(),
            rest,
            left: None,
            settings,
            _subscriptions: subs,
        }
    }

    /// Draws `notices` over every screen.
    #[must_use]
    pub fn with_notices(mut self, notices: Rc<[AnyView]>) -> Self {
        self.notices = notices;
        self
    }

    /// Gives the focus back to what had it before its view went away, once
    /// that view was drawn again and unless something else took the focus.
    fn give_back_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.left.is_none() {
            return;
        }
        cx.defer_in(window, |this, window, cx| {
            if !this.rest.is_focused(window) {
                this.left = None;
            } else if let Some(left) = this.left.take_if(|f| f.is_rendered(window)) {
                window.focus(&left, cx);
            }
        });
    }

    /// The view of `kind`; one not there yet is built after this frame. A
    /// constructor changes what others follow, and during a draw GPUI does
    /// not tell them (G-768).
    fn view(
        &mut self,
        kind: RouteKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        let built = self.views.get(&kind).cloned();
        if built.is_none() {
            cx.defer_in(window, move |this, window, cx| {
                if !this.views.contains_key(&kind)
                    && let Some(v) = this.registry.build(kind, window, cx)
                {
                    this.views.insert(kind, v);
                    cx.notify();
                }
            });
        }
        built
    }
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        metrics::count_frame();
        self.give_back_focus(window, cx);
        let m = self.models.read(cx);
        let kind = m.navigator.read(cx).main().kind();
        if kind == RouteKind::Server && !m.shown_tree().read(cx).groups().is_empty() {
            metrics::channel_list_drawn();
        }
        let content = self.view(kind, window, cx);
        // Under the settings it is drawn again on a change of its own, and
        // not with each step in them.
        let content = content.map(|view| {
            if self.settings {
                let full = StyleRefinement::default().size_full();
                view.cached(full).into_any_element()
            } else {
                view.into_any_element()
            }
        });
        let toasts = Toasts::global(cx);
        if let Some(toasts) = &toasts {
            toasts.update(cx, |t, _| t.keep_marks(self.settings));
        }
        // The settings window (UI-15) lies over the route's view; that view
        // stays built, so closing settings returns to it as it was.
        let settings = (self.settings)
            .then(|| self.view(RouteKind::Settings, window, cx))
            .flatten();
        let shell = div()
            .relative()
            .size_full()
            .capture_key_down(|event, _, cx| {
                if crate::voice::shortcuts::window::key_down(event, cx) {
                    cx.stop_propagation();
                }
            })
            .capture_key_up(|event, _, cx| {
                crate::voice::shortcuts::window::key_up(Some(&event.keystroke.key), cx);
                crate::voice::ring_keys::key_up(Some(&event.keystroke.key), cx);
            })
            .on_key_down(|event, _, cx| {
                if crate::voice::ring_keys::key_down(event, cx) {
                    cx.stop_propagation();
                }
            })
            .on_modifiers_changed(|event, _, cx| {
                crate::voice::shortcuts::window::modifiers_changed(event.modifiers, cx);
            })
            .capture_any_mouse_down(|_, _, cx| crate::desktop::idle::input(cx))
            .on_mouse_move(|_, _, cx| crate::desktop::idle::input(cx))
            .on_scroll(|_, _, cx| crate::desktop::idle::input(cx))
            .child(owncord_ui::finger::back_is_escape())
            // Its own element, without a size: focus would follow every
            // click on the shell itself.
            .child(div().absolute().track_focus(&self.rest))
            .children(content)
            .children(settings.map(|v| {
                let cover = owncord_ui::toast::under_dialog();
                div().absolute().inset_0().child(v).child(cover)
            }))
            .children(self.notices.iter().cloned())
            // Last: the toasts lie over the route, settings and dialogs.
            .children(toasts);
        window_frame().child(inside(window.insets().effective(), shell))
    }
}

/// `content` within what a phone keeps along the edges for its notch, its
/// home bar and its keyboard. A desktop keeps nothing.
fn inside(kept: Edges<Pixels>, content: impl IntoElement) -> Div {
    div()
        .size_full()
        .pt(kept.top)
        .pr(kept.right)
        .pb(kept.bottom)
        .pl(kept.left)
        .child(content)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Arc;

    use gpui::{AppContext as _, TestAppContext, VisualTestContext, px, size};
    use owncord_client::SettingsStore;
    use owncord_client::types::SessionId;
    use owncord_viewmodel::{VoiceControl, fixtures};

    use super::*;

    /// A view with one element that can have the focus.
    struct Page(FocusHandle);

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().child(div().track_focus(&self.0))
        }
    }

    /// Edge case: the keyboard of a phone comes up over a notch and a home
    /// bar. The shell keeps clear of all three.
    #[gpui::test]
    fn the_shell_keeps_clear_of_notch_and_keyboard(cx: &mut TestAppContext) {
        struct Phone;
        impl Render for Phone {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let edges = |top, bottom| Edges {
                    top: px(top),
                    bottom: px(bottom),
                    ..Edges::default()
                };
                let insets = gpui::WindowInsets {
                    safe_area: edges(59., 34.),
                    ime: edges(0., 336.),
                    ..Default::default()
                };
                let shell = div().size_full().debug_selector(|| "shell".into());
                inside(insets.effective(), shell)
            }
        }
        owncord_ui::testing::init(cx);
        let (_, _, mut vcx) =
            owncord_ui::testing::open_window(cx, size(px(393.), px(852.)), |_, cx| {
                cx.new(|_| Phone)
            });
        let shell = vcx.debug_bounds("shell").unwrap();
        assert_eq!(shell.top(), px(59.));
        assert_eq!(shell.size, size(px(393.), px(852. - 59. - 336.)));
    }

    /// Edge case: nothing has the focus, or what had it is gone. The keys
    /// for mute work all the same, and the focus returns with its view.
    #[gpui::test]
    fn the_voice_keys_work_whatever_has_the_focus(cx: &mut TestAppContext) {
        owncord_ui::testing::init(cx);
        let sent = Rc::new(RefCell::new(Vec::new()));
        let (out, field) = (Rc::clone(&sent), cx.update(|cx| cx.focus_handle()));
        let models = cx.update(|cx| {
            let models = fixtures::models(cx);
            let (task, calls) = crate::voice::shortcuts::start_with(
                Arc::new(SettingsStore::new()),
                &models,
                Box::new(move |c| out.borrow_mut().push(c)),
                Box::new(|_| {}),
                Box::new(|_| {}),
                cx,
            );
            task.detach();
            calls.detach();
            models
        });
        let mut registry = DestinationRegistry::new();
        let f = field.clone();
        registry.register(RouteKind::Server, move |_, cx| {
            let f = f.clone();
            cx.new(|_| Page(f)).into()
        });
        let (m, registry) = (models.clone(), Rc::new(registry));
        let (_, _, mut vcx) =
            owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), move |w, cx| {
                cx.new(|cx| AppShell::new(m, registry, w, cx))
            });
        let navigate = |to: Option<SessionId>, vcx: &mut VisualTestContext| {
            let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
            vcx.update(|_, cx| {
                navigator.update(cx, |n, cx| {
                    match to {
                        Some(session) => n.open_server(session),
                        None => n.show_connect(),
                    };
                    cx.notify();
                });
            });
            vcx.run_until_parked();
        };
        vcx.simulate_keystrokes("ctrl-m");
        assert_eq!(*sent.borrow(), [VoiceControl::Mute(true)], "no focus yet");

        let session = SessionId::new(1).unwrap();
        navigate(Some(session), &mut vcx);
        vcx.update(|window, cx| window.focus(&field, cx));
        vcx.run_until_parked();
        navigate(None, &mut vcx);
        assert!(!vcx.update(|window, _| field.is_focused(window)));
        vcx.simulate_modifiers_change(gpui::Modifiers::control());
        vcx.simulate_modifiers_change(gpui::Modifiers::none());
        vcx.simulate_keystrokes("ctrl-m");
        assert_eq!(sent.borrow().last(), Some(&VoiceControl::Mute(false)));
        navigate(Some(session), &mut vcx);
        assert!(vcx.update(|window, _| field.is_focused(window)));
    }

    /// Counts its draws.
    struct Counted(Rc<std::cell::Cell<u32>>);

    impl Render for Counted {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.set(self.0.get() + 1);
            div().size_full()
        }
    }

    /// The screen under the settings window is drawn on a change of its own,
    /// and not with the settings.
    #[gpui::test]
    fn the_settings_do_not_draw_the_screen_behind(cx: &mut TestAppContext) {
        owncord_ui::testing::init(cx);
        let models = cx.update(fixtures::models);
        let draws: [Rc<std::cell::Cell<u32>>; 2] = Default::default();
        let [behind, page] = draws
            .clone()
            .map(|d| cx.update(|cx| cx.new(|_| Counted(d))));
        let mut registry = DestinationRegistry::new();
        for (kind, view) in [
            (RouteKind::Connect, behind.clone()),
            (RouteKind::Settings, page.clone()),
        ] {
            registry.register(kind, move |_, _| view.clone().into());
        }
        let (m, registry) = (models.clone(), Rc::new(registry));
        let (_, _, mut vcx) =
            owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), move |w, cx| {
                cx.new(|cx| AppShell::new(m, registry, w, cx))
            });
        let mut drawn = |act: &dyn Fn(&mut gpui::App)| {
            vcx.run_until_parked();
            let before = draws.clone().map(|d| d.get());
            vcx.update(|_, cx| act(cx));
            vcx.run_until_parked();
            [0, 1].map(|i| draws[i].get() != before[i])
        };
        let settings = |open: bool| {
            let navigator = models.clone();
            move |cx: &mut gpui::App| {
                let navigator = navigator.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    if open {
                        n.reopen_settings();
                    } else {
                        n.close_settings();
                    }
                    cx.notify();
                });
            }
        };
        assert_eq!(drawn(&settings(true)), [true, true]);
        let step = |cx: &mut gpui::App| page.update(cx, |_, cx| cx.notify());
        assert_eq!(drawn(&step), [false, true], "a step in the settings");
        let own = |cx: &mut gpui::App| behind.update(cx, |_, cx| cx.notify());
        assert!(drawn(&own)[0], "a change of its own");
        assert!(drawn(&settings(false))[0], "the settings close");
    }

    /// A control of a settings window that is there until it is used up.
    struct Control {
        focus: FocusHandle,
        gone: bool,
        /// What had the focus when the window heard that it was lost.
        lost: Option<FocusHandle>,
    }

    impl Render for Control {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let gone = self.gone;
            div().children((!gone).then(|| div().track_focus(&self.focus)))
        }
    }

    /// Edge case: signed out, a control of the settings window goes away.
    /// The window looks after the focus itself, so it is left alone.
    #[gpui::test]
    fn a_focus_lost_in_the_settings_is_left_to_them(cx: &mut TestAppContext) {
        owncord_ui::testing::init(cx);
        let (models, control) = cx.update(|cx| {
            let models = fixtures::models(cx);
            let control = cx.new(|cx| Control {
                focus: cx.focus_handle(),
                gone: false,
                lost: None,
            });
            (models, control)
        });
        let mut registry = DestinationRegistry::new();
        let c = control.clone();
        registry.register(RouteKind::Settings, move |window, cx| {
            c.update(cx, |c, cx| {
                window.focus(&c.focus, cx);
                cx.on_focus_lost(window, |c, window, cx| c.lost = window.focused(cx))
                    .detach();
            });
            c.clone().into()
        });
        let (m, registry) = (models.clone(), Rc::new(registry));
        let (_, _, mut vcx) =
            owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), move |w, cx| {
                cx.new(|cx| AppShell::new(m, registry, w, cx))
            });
        let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
        navigator.update(&mut vcx, |n, cx| {
            n.open_settings(owncord_viewmodel::SettingsTab::Appearance);
            cx.notify();
        });
        vcx.run_until_parked();
        control.update(&mut vcx, |c, cx| {
            c.gone = true;
            cx.notify();
        });
        vcx.run_until_parked();
        let (lost, had) = vcx.read_entity(&control, |c, _| (c.lost.clone(), c.focus.clone()));
        assert_eq!(lost, Some(had));
    }
}
