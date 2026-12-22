//! The window root: renders the destination of the navigator's route from
//! the registry (section 10.2), inside the window frame. It never names a
//! feature.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyView, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Window, div,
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
        let subs = vec![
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
            _subscriptions: subs,
        }
    }

    /// Draws `notices` over every screen.
    #[must_use]
    pub fn with_notices(mut self, notices: Rc<[AnyView]>) -> Self {
        self.notices = notices;
        self
    }

    fn view(
        &mut self,
        kind: RouteKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        if let Some(v) = self.views.get(&kind) {
            return Some(v.clone());
        }
        let v = self.registry.build(kind, window, cx)?;
        self.views.insert(kind, v.clone());
        Some(v)
    }
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        metrics::count_frame();
        let m = self.models.read(cx);
        let kind = m.navigator.read(cx).main().kind();
        if kind == RouteKind::Server && !m.tree.read(cx).groups().is_empty() {
            metrics::channel_list_drawn();
        }
        let settings_open = m.navigator.read(cx).settings().is_some();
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
                .children(content)
                .children(settings.map(|v| div().absolute().inset_0().child(v)))
                .children(self.notices.iter().cloned())
                // Last: the toasts lie over the route, settings and dialogs.
                .children(Toasts::global(cx)),
        )
    }
}
