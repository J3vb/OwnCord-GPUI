//! The keys the user picked are the ones bound: from the start on, and again
//! after each change.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Task};
use owncord_client::keybinds::Keys;
use owncord_client::{SettingGroup, SettingsStore};
use owncord_services::follow_settings;

/// Binds the picked keys in `store` while the returned tasks live.
pub(crate) fn follow(store: &Arc<SettingsStore>, cx: &mut App) -> [Task<()>; 2] {
    let bound: Rc<RefCell<Option<Keys>>> = Rc::default();
    [SettingGroup::App, SettingGroup::Voice].map(|group| {
        let (weak, bound) = (Arc::downgrade(store), Rc::clone(&bound));
        follow_settings(store, group, cx, move |_, cx| {
            let Some(store) = weak.upgrade() else {
                return;
            };
            let keys = Keys::load(&store);
            if bound.borrow().as_ref() == Some(&keys) {
                return;
            }
            feat_chat::actions::rebind(&keys, cx);
            feat_voice_ui::rebind(&keys, cx);
            *bound.borrow_mut() = Some(keys);
        })
    })
}
