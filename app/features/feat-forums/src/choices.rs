//! The user's forum layout and guidelines choices: followed from the settings
//! into the view model, and kept when changed.

use std::rc::Rc;

use gpui::{App, Entity};
use owncord_client::settings::registry;
use owncord_client::{GroupValues, SettingGroup, SettingValue, SettingsStore};
use owncord_viewmodel::{ForumChoices, ForumLayout, ViewModels};

use crate::ForumActions;

fn choices(values: &GroupValues) -> ForumChoices {
    ForumChoices {
        layout: ForumLayout::of_id(values.text(registry::FORUM_LAYOUT)).unwrap_or_default(),
        guidelines: values.bool(registry::FORUM_GUIDELINES),
    }
}

/// Keeps the view model's choices as the settings have them.
pub(crate) fn follow_choices(store: &SettingsStore, models: &Entity<ViewModels>, cx: &mut App) {
    let mut rx = store.subscribe(SettingGroup::TextImages);
    let first = choices(&rx.borrow());
    models.update(cx, |m, cx| m.set_forum_choices(first, cx));
    let models = models.downgrade();
    cx.spawn(async move |cx| {
        while rx.changed().await.is_ok() {
            let now = choices(&rx.borrow_and_update());
            let gone = models.update(cx, |m, cx| m.set_forum_choices(now, cx));
            if gone.is_err() {
                return;
            }
        }
    })
    .detach();
}

/// Keeps one of the choices.
pub(crate) fn keep(actions: &Rc<dyn ForumActions>, key: &'static str, value: SettingValue) {
    // The key is one of the registry's and takes this value.
    actions.store().set(key, value).ok();
}
