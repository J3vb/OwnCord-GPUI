//! The line under the sign-in form that says, before it is done for the
//! first time, that the app asks GitHub for newer versions (UI-134), with
//! the switch that Settings > About has too.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div,
};
use owncord_client::SettingsStore;
use owncord_client::settings::{SettingValue, registry};
use owncord_ui::{Key, Text, Theme, Toggle};

/// The line; it draws nothing once `first` says no.
pub struct UpdateChecksLine {
    store: Arc<SettingsStore>,
    first: Rc<dyn Fn() -> bool>,
}

impl UpdateChecksLine {
    /// The line for the setting in `store`, while `first` holds.
    pub fn new(
        store: Arc<SettingsStore>,
        first: impl Fn() -> bool + 'static,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|_| Self {
            store,
            first: Rc::new(first),
        })
    }

    fn set(&mut self, on: bool, cx: &mut Context<Self>) {
        self.store
            .set(registry::UPDATE_CHECKS, SettingValue::Bool(on))
            .ok();
        cx.notify();
    }
}

impl Render for UpdateChecksLine {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !(self.first)() {
            return div();
        }
        let t = *Theme::of(cx);
        let me = cx.entity().downgrade();
        let on = self.store.bool(registry::UPDATE_CHECKS);
        div()
            .debug_selector(|| "update-checks-line".into())
            .mt(t.space.s5)
            .pt(t.space.s4)
            .border_t_1()
            .border_color(t.colors.border)
            .flex()
            .items_center()
            .gap(t.space.s3)
            .text_size(t.text.xs)
            .text_color(t.colors.text_muted)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Text::new(Key::UpdateChecksFirst).resolve()),
            )
            .child(
                div()
                    .flex_none()
                    .debug_selector(|| "update-checks-switch".into())
                    .child(
                        Toggle::new("update-checks-switch", on).on_change(move |on, _, cx| {
                            me.update(cx, |this, cx| this.set(on, cx)).ok();
                        }),
                    ),
            )
    }
}
