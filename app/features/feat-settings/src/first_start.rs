//! The card on the sign-in screen that says, before it is done for the first
//! time, that the app asks GitHub for newer versions (UI-134). Settings >
//! About has the same choice.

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
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::{RouteKind, ViewModels};

/// The card; it draws nothing once it was answered or `first` says no.
pub struct FirstStart {
    store: Arc<SettingsStore>,
    models: Entity<ViewModels>,
    first: Rc<dyn Fn() -> bool>,
    _route: Subscription,
}

impl FirstStart {
    /// The card for the settings in `store`, while `first` holds.
    pub fn new(
        store: Arc<SettingsStore>,
        models: Entity<ViewModels>,
        first: impl Fn() -> bool + 'static,
        cx: &mut App,
    ) -> Entity<Self> {
        let navigator = models.read(cx).navigator.clone();
        cx.new(|cx| Self {
            store,
            models,
            first: Rc::new(first),
            _route: cx.observe(&navigator, |_, _, cx| cx.notify()),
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let navigator = self.models.read(cx).navigator.read(cx);
        let signing_in =
            navigator.main().kind() == RouteKind::Connect && navigator.settings().is_none();
        if !signing_in || self.store.bool(registry::UPDATE_NOTICE) || !(self.first)() {
            return div();
        }
        let t = *Theme::of(cx);
        let c = t.colors;
        popup(&t)
            .debug_selector(|| "first-start".into())
            .absolute()
            .right(px(12.))
            .bottom(px(12.))
            // In a window of the first size this stays beside the form.
            .w(px(224.))
            .p(px(14.))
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
