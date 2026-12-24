//! The whole call in a window of its own.

use std::rc::Rc;

use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Window, div, px,
};
use owncord_ui::chrome::{request_client_decorations, window_frame};
use owncord_ui::toast::Toasts;
use owncord_ui::voice::call_name;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{ViewModels, VoiceCall};

use super::keys::{let_keys_go, voice_keys};
use crate::actions::CallActions;
use crate::preview::PreviewPlace;
use crate::view::call_view::CallView;
use crate::view::dock::DOCK;
use crate::{Own, Pickers};

/// The whole call in a window of its own.
pub(super) struct CallWindow {
    view: Entity<CallView>,
    pickers: Entity<Pickers>,
    actions: Rc<dyn CallActions>,
    /// What is said about the call while it is here.
    toasts: Entity<Toasts>,
    title: gpui::SharedString,
    _subscriptions: [Subscription; 3],
}

impl CallWindow {
    pub(super) fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        own: Own,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        request_client_decorations(window);
        let voice = models.read(cx).voice.clone();
        let at = PreviewPlace::CallWindow;
        let named = cx.observe_in(&voice, window, |this: &mut Self, voice, window, cx| {
            this.name_window(voice.read(cx), window);
        });
        let keys = let_keys_go(&actions, window, cx);
        let pickers = Pickers::new(&own, window, cx);
        let view = cx.new(|cx| CallView::new(models, Rc::clone(&actions), own, at, window, cx));
        // Keys reach the call before anything in it has been clicked.
        window.focus(&view.read(cx).keys(), cx);
        // Nor after what had the focus is gone.
        let lost = cx.on_focus_lost(window, |this: &mut Self, window, cx| {
            window.focus(&this.view.read(cx).keys(), cx);
        });
        let mut this = Self {
            _subscriptions: [named, keys, lost],
            actions,
            pickers,
            view,
            toasts: Toasts::of_call(px(DOCK), cx),
            title: Default::default(),
        };
        this.name_window(voice.read(cx), window);
        this
    }

    fn name_window(&mut self, voice: &VoiceCall, window: &mut Window) {
        let title = Text::new(Key::CallWindowTitle)
            .arg("name", call_name(voice))
            .resolve();
        // Once the call is over the window is about to close.
        if voice.place().is_some() && title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
    }
}

impl Render for CallWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = div()
            .debug_selector(|| "call-window".into())
            .size_full()
            .bg(Theme::of(cx).colors.bg_primary)
            .child(self.view.clone())
            .child(self.pickers.clone())
            .child(self.toasts.clone());
        window_frame().child(voice_keys(content, &self.actions))
    }
}
