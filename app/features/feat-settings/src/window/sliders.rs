//! The sliders of the numbers a page sets with one, each with what a move of
//! it does.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Context, Subscription, Window};
use owncord_client::SettingValue;
use owncord_client::settings::registry::{self, SettingKind};
use owncord_ui::SliderField;

use super::SettingsWindow;
use crate::SettingsActions;
use crate::controls::{level_at, level_place};
use crate::pages;

pub(super) fn page_sliders(
    actions: &Rc<dyn SettingsActions>,
    subs: &mut Vec<Subscription>,
    window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> HashMap<&'static str, SliderField> {
    let mut sliders = HashMap::new();
    for key in pages::SLIDERS {
        let kind = registry::find(key).map(|d| &d.kind);
        if let Some(SettingKind::Level(levels)) = kind {
            let at = level_place(levels, actions.store().int(key));
            let last = i64::try_from(levels.len()).unwrap_or(1) - 1;
            let slider = SliderField::new(0, last, 1, at, cx);
            // Applied when the thumb is let go: a level that moves the
            // page under the mouse would drag the thumb along.
            subs.push(slider.subscribe_released(
                window,
                cx,
                move |this: &mut SettingsWindow, at, _, cx| {
                    this.set_int(key, level_at(levels, at), cx);
                },
            ));
            sliders.insert(*key, slider);
            continue;
        }
        let Some(SettingKind::Int { min, max }) = kind else {
            continue;
        };
        let slider = SliderField::new(*min, *max, 1, actions.store().int(key), cx);
        subs.push(slider.subscribe(
            window,
            cx,
            move |this: &mut SettingsWindow, value, _, cx| {
                this.actions.store().set(key, SettingValue::Int(value)).ok();
                cx.notify();
            },
        ));
        sliders.insert(*key, slider);
    }
    sliders
}
