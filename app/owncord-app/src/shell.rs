//! The window root: renders the destination of the navigator's route from
//! the registry (section 10.2), inside the window frame. It never names a
//! feature.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyView, App, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Window, div,
};
use owncord_client::types::SessionId;
use owncord_ui::DestinationRegistry;
use owncord_ui::chrome::window_frame;
use owncord_ui::toast::{self, Toasts};
use owncord_viewmodel::{RouteKind, ViewModels};

use crate::metrics;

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
                if this.settings_open(cx) {
                    return;
                }
                let had = window.focused(cx);
                if had.as_ref().is_none_or(|f| !f.is_rendered(window)) {
                    this.left = had;
                    window.focus(&this.rest, cx);
                }
            }),
            cx.observe(&navigator, |this, navigator, cx| {
                let server = navigator.read(cx).session();
                let before = std::mem::replace(&mut this.shown, server);
                if before.is_some() && before != server {
                    // Left the server: what the toasts said was about it.
                    toast::clear(cx);
                }
                cx.notify();
            }),
            // Closed (to the tray, D-42): nothing is being read, whatever
            // the last activation callback said.
            cx.on_release(|this: &mut Self, cx| {
                let navigator = this.models.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    if n.set_window_focused(false) {
                        cx.notify();
                    }
                });
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                let active = window.is_window_active();
                if !active {
                    crate::voice_keys::key_up(None, cx);
                    crate::call_keys::key_up(None, cx);
                }
                if active {
                    crate::platform::push_badge_from(window, cx);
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
        Self {
            models,
            registry,
            shown,
            views: HashMap::new(),
            notices: Rc::default(),
            rest,
            left: None,
            _subscriptions: subs,
        }
    }

    /// Draws `notices` over every screen.
    #[must_use]
    pub fn with_notices(mut self, notices: Rc<[AnyView]>) -> Self {
        self.notices = notices;
        self
    }

    fn settings_open(&self, cx: &App) -> bool {
        self.models.read(cx).navigator.read(cx).settings().is_some()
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
        let settings_open = self.settings_open(cx);
        let content = self.view(kind, window, cx);
        // The settings window (UI-15) lies over the route's view; that view
        // stays built, so closing settings returns to it as it was.
        let settings = settings_open
            .then(|| self.view(RouteKind::Settings, window, cx))
            .flatten();
        window_frame().child(
            div()
                .relative()
                .size_full()
                .capture_key_down(|event, _, cx| {
                    if crate::voice_keys::key_down(event, cx) {
                        cx.stop_propagation();
                    }
                })
                .capture_key_up(|event, _, cx| {
                    crate::voice_keys::key_up(Some(&event.keystroke.key), cx);
                    crate::call_keys::key_up(Some(&event.keystroke.key), cx);
                })
                .on_key_down(|event, _, cx| {
                    if crate::call_keys::key_down(event, cx) {
                        cx.stop_propagation();
                    }
                })
                .on_modifiers_changed(|event, _, cx| {
                    crate::voice_keys::modifiers_changed(event.modifiers, cx);
                })
                .capture_any_mouse_down(|_, _, cx| crate::idle::input(cx))
                .on_mouse_move(|_, _, cx| crate::idle::input(cx))
                .on_scroll(|_, _, cx| crate::idle::input(cx))
                // Its own element, without a size: focus would follow every
                // click on the shell itself.
                .child(div().absolute().track_focus(&self.rest))
                .children(content)
                .children(settings.map(|v| div().absolute().inset_0().child(v)))
                .children(self.notices.iter().cloned())
                // Last: the toasts lie over the route, settings and dialogs.
                .children(Toasts::global(cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Arc;

    use gpui::{AppContext as _, TestAppContext, VisualTestContext, px, size};
    use owncord_client::SettingsStore;
    use owncord_client::types::SessionId;
    use owncord_viewmodel::{TimeZone, VoiceControl};

    use super::*;

    /// A view with one element that can have the focus.
    struct Page(FocusHandle);

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().child(div().track_focus(&self.0))
        }
    }

    /// Edge case: nothing has the focus, or what had it is gone. The keys
    /// for mute work all the same, and the focus returns with its view.
    #[gpui::test]
    fn the_voice_keys_work_whatever_has_the_focus(cx: &mut TestAppContext) {
        owncord_ui::testing::init(cx);
        let sent = Rc::new(RefCell::new(Vec::new()));
        let (out, field) = (Rc::clone(&sent), cx.update(|cx| cx.focus_handle()));
        let models = cx.update(|cx| {
            let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            let (task, calls) = crate::voice_keys::start_with(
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
            let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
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
