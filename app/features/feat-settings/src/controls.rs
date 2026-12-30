//! The controls the settings pages draw, and how the window reads and
//! changes the setting behind each.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::SettingValue;
use owncord_client::settings::registry::{self, SettingKind};
use owncord_client::types::DeviceKind;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, Toggle, UserText};

use crate::SettingsActions;
use crate::pages;
use crate::window::SettingsWindow;

/// What a switch does with the value picked.
pub(crate) type SetSwitch<T> = Rc<dyn Fn(&mut T, bool, &mut Context<T>)>;

/// The switch drawn for `name`: `set` runs with the new value. Its selector
/// names what a click does, `settings-<name>-off` while on and `-on` while
/// off.
pub(crate) fn on_off<T: 'static>(
    name: &str,
    on: bool,
    enabled: bool,
    set: SetSwitch<T>,
    cx: &mut Context<T>,
) -> AnyElement {
    let me = cx.entity().downgrade();
    let to = if on { "off" } else { "on" };
    Toggle::new(SharedString::from(format!("settings-{name}")), on)
        .enabled(enabled)
        .selector(format!("settings-{name}-{to}"))
        .on_change(move |on, _, cx| {
            me.update(cx, |this, cx| set(this, on, cx)).ok();
        })
        .into_any_element()
}

/// The place of `value` among `levels`, for a slider over them.
pub(crate) fn level_place(levels: &[i64], value: i64) -> i64 {
    let at = levels.iter().position(|l| *l == value).unwrap_or(0);
    i64::try_from(at).unwrap_or(0)
}

/// The level at `place`, the reverse of [`level_place`].
pub(crate) fn level_at(levels: &[i64], place: i64) -> i64 {
    let at = usize::try_from(place).unwrap_or(0);
    levels.get(at).or(levels.last()).copied().unwrap_or(0)
}

/// Where the slider of the number setting `key` stands.
pub(crate) fn slider_place(actions: &dyn SettingsActions, key: &str) -> i64 {
    let value = actions.store().int(key);
    match registry::find(key).map(|d| &d.kind) {
        Some(SettingKind::Level(levels)) => level_place(levels, value),
        _ => value,
    }
}

/// The last part of a setting's key, which names its controls.
fn short_name(key: &'static str) -> &'static str {
    key.rsplit('.').next().unwrap_or(key)
}

impl SettingsWindow {
    /// The system's own choice for `kind`, with the device it is now.
    pub(crate) fn default_device(&self, kind: DeviceKind) -> Text {
        match self.default_of(kind) {
            Some(d) => Text::new(Key::SettingsDeviceDefaultNamed)
                .arg("name", UserText::new(d.name.to_string()).0),
            None => Text::new(Key::SettingsDeviceDefault),
        }
    }

    /// Sets the on/off setting `key`.
    pub fn set_switch(&mut self, key: &'static str, on: bool, cx: &mut Context<Self>) {
        self.actions.store().set(key, SettingValue::Bool(on)).ok();
        cx.notify();
    }

    /// The switch for the on/off setting `key`.
    pub(crate) fn switch(
        &self,
        key: &'static str,
        _: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = self.switch_on(key);
        let name = short_name(key);
        let set: SetSwitch<SettingsWindow> =
            Rc::new(move |this, value, cx| this.set_switch(key, value, cx));
        on_off(name, on, true, set, cx)
    }

    /// Whether the on/off setting `key` is on.
    pub(crate) fn switch_on(&self, key: &str) -> bool {
        self.actions.store().bool(key)
    }

    /// The slider for the number setting `key` and its value (or `shown`,
    /// what the app draws when that differs), worded by `label` (`{value}`).
    pub(crate) fn slider(
        &self,
        key: &'static str,
        label: Key,
        shown: Option<i64>,
        cx: &App,
    ) -> AnyElement {
        self.slider_in(key, label, shown, false, cx)
    }

    /// A [`slider`](Self::slider), over the whole width if `wide`.
    pub(crate) fn slider_in(
        &self,
        key: &'static str,
        label: Key,
        shown: Option<i64>,
        wide: bool,
        cx: &App,
    ) -> AnyElement {
        let name = short_name(key);
        let value = shown.unwrap_or_else(|| self.actions.store().int(key));
        div()
            .flex()
            .items_center()
            .gap(Theme::of(cx).space.s3)
            .children(self.sliders.get(key).map(|s| {
                div()
                    .debug_selector(move || format!("settings-{name}-slider"))
                    .map(|d| match wide {
                        true => d.flex_1().min_w_0(),
                        false => d.w(px(180.)),
                    })
                    .child(s.render())
            }))
            .child(self.value(name, label, value, cx))
            .into_any_element()
    }

    /// The zoom slider, the level under the thumb, and Reset.
    pub(crate) fn zoom_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let zoomed = self.actions.store().int(registry::ZOOM) != registry::DEFAULT_ZOOM;
        let under_thumb = (self.sliders.get(registry::ZOOM))
            .map(|s| level_at(registry::ZOOM_LEVELS, s.value(cx)));
        let reset = Button::new(
            "settings-zoom-reset",
            ButtonKind::Secondary,
            Text::new(Key::AppearanceZoomReset),
        )
        .disabled(!zoomed)
        .on_click({
            let this = cx.weak_entity();
            move |_, cx| {
                this.update(cx, |this, cx| {
                    this.set_int(registry::ZOOM, registry::DEFAULT_ZOOM, cx);
                })
                .ok();
            }
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(Theme::of(cx).space.s3)
            .child(self.slider(registry::ZOOM, Key::SettingPercent, under_thumb, cx))
            .child(
                div()
                    .debug_selector(|| "settings-zoom-reset".into())
                    .child(reset),
            )
            .into_any_element()
    }

    /// Sets the number setting `key`; an invalid value changes nothing.
    pub(crate) fn set_int(&mut self, key: &'static str, value: i64, cx: &mut Context<Self>) {
        self.actions.store().set(key, SettingValue::Int(value)).ok();
        cx.notify();
    }

    /// Moves the zoom slider when the level changed another way (the keys,
    /// Reset); a thumb that is being dragged stays under the mouse.
    pub(crate) fn follow_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let level = self.actions.store().int(registry::ZOOM);
        if self.zoom_shown != level {
            self.zoom_shown = level;
            if let Some(slider) = self.sliders.get(registry::ZOOM) {
                slider.set_value(level_place(registry::ZOOM_LEVELS, level), window, cx);
            }
        }
    }

    /// A number drawn as text, `settings-<name>-value` for tests.
    pub(crate) fn value(&self, name: &'static str, label: Key, value: i64, cx: &App) -> AnyElement {
        let t = Theme::of(cx);
        div()
            .debug_selector(move || format!("settings-{name}-value"))
            .min_w(px(48.))
            .text_right()
            .text_size(t.text.sm)
            .text_color(t.colors.text_muted)
            .child(Text::new(label).arg("value", value.to_string()).resolve())
            .into_any_element()
    }

    /// Sets the text setting `key`; an invalid value changes nothing.
    pub fn set_text(&mut self, key: &'static str, value: &str, cx: &mut Context<Self>) {
        let value = SettingValue::Text(Arc::from(value));
        self.actions.store().set(key, value).ok();
        cx.notify();
    }

    /// The text setting `key`.
    pub(crate) fn text_setting(&self, key: &str) -> String {
        self.actions.store().text(key)
    }

    /// A squared segmented control for the choice setting `key`
    /// (`settings-<name>-<value>`).
    pub(crate) fn choice(
        &self,
        key: &'static str,
        options: &[(&'static str, Key)],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen = self.text_setting(key);
        let at = options.iter().position(|(v, _)| *v == chosen).unwrap_or(0);
        let Some(focus) = self.choice_focus.get(key) else {
            return div().into_any_element();
        };
        let values: Vec<&'static str> = options.iter().map(|(v, _)| *v).collect();
        let me = cx.entity().downgrade();
        let set: pages::SetSegment = Rc::new(move |i, _, cx| {
            let Some(value) = values.get(i) else {
                return;
            };
            me.update(cx, |this, cx| this.set_text(key, value, cx)).ok();
        });
        pages::segments(short_name(key), options, focus, at, true, set, window, cx)
    }
}
