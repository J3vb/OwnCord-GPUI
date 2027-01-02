//! The screen share testing part of Diagnostics & logs (UI-262).

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, ParentElement as _, Styled as _, Window,
    div, px,
};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_ui::kit::{Button, ButtonKind, MenuItem};
use owncord_ui::{Key, Text};

use crate::SettingsWindow;
use crate::pages::{Setting, section};

pub(crate) const MODE: Setting = Setting::noted(
    registry::SHARE_TEST,
    Key::ShareTestMode,
    Key::ShareTestModeDesc,
);

/// The modes in the order of the list; the first is no test.
pub const MODES: [(&str, Key); 7] = [
    ("legacy", Key::ShareTestNormal),
    ("detail-resolution", Key::ShareTestSharpSize),
    ("detail-balanced", Key::ShareTestSharpBoth),
    ("detail-framerate", Key::ShareTestSharpRate),
    ("motion-resolution", Key::ShareTestSmoothSize),
    ("motion-balanced", Key::ShareTestSmoothBoth),
    ("motion-framerate", Key::ShareTestSmoothRate),
];

impl SettingsWindow {
    /// The Screen share testing section.
    pub(crate) fn share_test_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.text_setting(registry::SHARE_TEST);
        let chosen = MODES.iter().find(|(word, _)| **word == *chosen);
        let label = chosen.map_or(MODES[0].1, |(_, label)| *label);
        let id = "settings-share_test";
        let button = Button::new(id, ButtonKind::Secondary, Text::new(label))
            .caret()
            .with_menu(self.share_test_items(cx));
        let control = div()
            .debug_selector(move || id.into())
            .max_w(px(320.))
            .child(button);
        section(Key::ShareTesting, [MODE.row(control, cx)], cx)
    }

    /// The modes as the menu offers them.
    pub fn share_test_items(&self, cx: &Context<Self>) -> Vec<MenuItem> {
        let item = |(word, label): (&'static str, Key)| {
            let me = cx.weak_entity();
            let pick = move |_: &mut Window, cx: &mut App| {
                me.update(cx, |this, cx| {
                    let word = SettingValue::Text(Arc::from(word));
                    this.actions.store().set(registry::SHARE_TEST, word).ok();
                    cx.notify();
                })
                .ok();
            };
            MenuItem::new(Text::new(label), pick)
        };
        MODES.into_iter().map(item).collect()
    }
}
