//! The card on the sign-in screen that says, before it is done for the first
//! time, that the app asks GitHub for newer versions (UI-134). Settings >
//! About has the same choice. In a narrow window it stands on the page, under
//! the form (UI-179).

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window, div, px,
};
use owncord_client::SettingsStore;
use owncord_client::settings::{SettingValue, registry};
use owncord_ui::dialog::popup;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, sign_in};
use owncord_viewmodel::{RouteKind, ViewModels};

use crate::bad_ending;

/// The card; it draws nothing once it was answered or `first` says no.
pub struct FirstStart {
    /// Whether this is the one under the form.
    on_page: bool,
    store: Arc<SettingsStore>,
    models: Entity<ViewModels>,
    first: Rc<dyn Fn() -> bool>,
    _route: Subscription,
    _bad_ending: Option<Subscription>,
}

impl FirstStart {
    /// The card for the settings in `store`, while `first` holds: the one in
    /// the corner, for over every screen. The one on the page goes to the
    /// sign-in screen.
    pub fn new(
        store: Arc<SettingsStore>,
        models: Entity<ViewModels>,
        first: impl Fn() -> bool + 'static,
        cx: &mut App,
    ) -> Entity<Self> {
        let first: Rc<dyn Fn() -> bool> = Rc::new(first);
        let page = Self::at(true, store.clone(), models.clone(), Rc::clone(&first), cx);
        sign_in::set_below_form(page.into(), cx);
        Self::at(false, store, models, first, cx)
    }

    fn at(
        on_page: bool,
        store: Arc<SettingsStore>,
        models: Entity<ViewModels>,
        first: Rc<dyn Fn() -> bool>,
        cx: &mut App,
    ) -> Entity<Self> {
        let navigator = models.read(cx).navigator.clone();
        cx.new(|cx| Self {
            on_page,
            store,
            models,
            first,
            _route: cx.observe(&navigator, |_, _, cx| cx.notify()),
            _bad_ending: bad_ending::follow(cx),
        })
    }

    fn answer(&mut self, on: bool, cx: &mut Context<Self>) {
        for (key, value) in [
            (registry::UPDATE_CHECKS, on),
            (registry::UPDATE_NOTICE, true),
        ] {
            self.store.set(key, SettingValue::Bool(value)).ok();
        }
        cx.notify();
    }

    fn button(
        id: &'static str,
        kind: ButtonKind,
        label: Key,
        on: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        div()
            .debug_selector(move || id.into())
            .child(
                Button::new(id, kind, Text::new(label))
                    .small()
                    .on_click(move |_, cx| {
                        me.update(cx, |this, cx| this.answer(on, cx)).ok();
                    }),
            )
            .into_any_element()
    }
}

impl Render for FirstStart {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let navigator = self.models.read(cx).navigator.read(cx);
        let signing_in =
            navigator.main().kind() == RouteKind::Connect && navigator.settings().is_none();
        if self.on_page != sign_in::is_narrow(window)
            || !signing_in
            || self.store.bool(registry::UPDATE_NOTICE)
            || !(self.first)()
            || (!self.on_page && bad_ending::shows(cx))
        {
            return div();
        }
        let t = *Theme::of(cx);
        let c = t.colors;
        let card = if self.on_page {
            div()
                .mt(px(16.))
                .py(px(12.))
                .rounded(t.radius.md)
                .bg(c.bg_secondary)
                .border_1()
                .border_color(c.border)
        } else {
            popup(&t)
                .absolute()
                .right(px(12.))
                .bottom(px(12.))
                // In a window of the first size this stays beside the form.
                .w(px(224.))
                .py(px(14.))
        };
        card.debug_selector(|| "first-start".into())
            .px(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_normal)
                    .child(
                        icon(IconName::Download)
                            .size(px(16.))
                            .text_color(c.accent_text),
                    )
                    .child(Text::new(Key::UpdateChecksTitle).resolve()),
            )
            .child(Text::new(Key::UpdateChecksFirst).resolve())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(Self::button(
                        "first-start-off",
                        ButtonKind::Secondary,
                        Key::UpdateChecksOff,
                        false,
                        cx,
                    ))
                    .child(Self::button(
                        "first-start-ok",
                        ButtonKind::Primary,
                        Key::UpdateChecksOk,
                        true,
                        cx,
                    )),
            )
    }
}
