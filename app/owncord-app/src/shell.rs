//! The window root: renders the destination of the navigator's route from
//! the registry (section 10.2), inside the window frame. It never names a
//! feature.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyView, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StyleRefinement, Styled as _, Subscription, Task, Window, div,
};
use owncord_client::types::SessionId;
use owncord_ui::DestinationRegistry;
use owncord_ui::chrome::window_frame;
use owncord_ui::toast::{self, Toasts};
use owncord_viewmodel::{Audience, RouteKind, ViewModels};

use crate::metrics;

/// How long a change on the screen behind the settings waits for others.
const CATCH_UP: Duration = Duration::from_secs(1);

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
    /// Whether the screen behind the settings stands still.
    held: bool,
    /// Draws that screen again soon.
    catching_up: Option<Task<()>>,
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
        // Notified when the screen behind the settings no longer shows what
        // is so. Who types or speaks and what moves by itself does not count.
        let behind = cx.new(|_| ());
        let mut subs = vec![
            cx.observe_in(&behind, window, |this, _, window, cx| {
                this.catch_up(window, cx);
            }),
            cx.on_focus_lost(window, |this, window, cx| {
                let had = window.focused(cx);
                if had.as_ref().is_none_or(|f| !f.is_rendered(window)) {
                    this.left = had;
                    window.focus(&this.rest, cx);
                }
            }),
            cx.observe_in(&navigator, window, |this, navigator, window, cx| {
                let settings = navigator.read(cx).settings().is_some();
                if std::mem::replace(&mut this.settings, settings) != settings {
                    // It may still settle, as a menu that closes without the
                    // focus: `catch_up` holds it.
                    this.held = false;
                    this.catch_up(window, cx);
                    // What was held shows what is so now, and the parts cached
                    // in it know their place only as of its last draw (G-865).
                    window.refresh();
                }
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
        for part in [Audience::Members, Audience::Messages] {
            subs.extend(ViewModels::follow(&models, part, behind.entity_id(), cx));
        }
        let servers = models.read(cx).servers.clone();
        subs.push(cx.observe(&servers, move |_, _, cx| {
            behind.update(cx, |(), cx| cx.notify());
        }));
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
            held: false,
            catching_up: None,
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

    /// Draws the screen behind the settings again in a moment, once for all
    /// that changes on it until then, and holds it as it is then.
    fn catch_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings || self.catching_up.is_some() {
            return;
        }
        self.catching_up = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(CATCH_UP).await;
            this.update_in(cx, |this, window, _| {
                this.catching_up = None;
                if this.settings {
                    this.held = true;
                    window.refresh();
                }
            })
            .ok();
        }));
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
        // Behind the settings, who speaks draws no frame: the tree is not read.
        if kind == RouteKind::Server
            && !self.settings
            && !m.shown_tree().read(cx).groups().is_empty()
        {
            metrics::channel_list_drawn();
        }
        let content = self.view(kind, window, cx);
        // Behind the settings it stands still (D-566).
        let content = content.map(|view| {
            let full = StyleRefinement::default().size_full();
            match (self.settings, self.held) {
                (false, _) => view.into_any_element(),
                (true, false) => view.cached(full).into_any_element(),
                (true, true) => view.cached(full).held().into_any_element(),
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
                .children(toasts),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Arc;

    use gpui::{TestAppContext, VisualTestContext, px, size};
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
    /// Counts its draws.
    struct Counted(Rc<std::cell::Cell<u32>>);

    impl Render for Counted {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.set(self.0.get() + 1);
            div().size_full()
        }
    }

    /// The screen under the settings window is not drawn with the settings.
    /// It has a second to settle; then a change of its own waits until they
    /// close.
    #[gpui::test]
    fn the_settings_do_not_draw_the_screen_behind(cx: &mut TestAppContext) {
        owncord_ui::testing::init(cx);
        let models =
            cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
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
        let clock = vcx.executor();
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
        assert!(drawn(&own)[0], "a menu that closes late");
        clock.advance_clock(CATCH_UP);
        assert_eq!(drawn(&step), [false, true], "a step in the settings");
        assert_eq!(drawn(&own), [false; 2], "a change of its own");
        assert!(drawn(&settings(false))[0], "the settings close");
    }
}
