//! What a menu is open on: that stays lit until the menu closes.

use gpui::{App, Context, DismissEvent, Entity, EntityId, WeakEntity};
use gpui_kit::component::menu::PopupMenu;

/// The menu that is open on something, if one is.
#[derive(Default)]
pub struct MenuMark(Option<EntityId>);

impl MenuMark {
    /// Whether a menu is open on it.
    pub fn is_open(&self) -> bool {
        self.0.is_some()
    }
}

/// Notes in `mark` that the menu `cx` builds is open, until it closes or goes
/// with what it was opened on.
pub(crate) fn note(mark: &Entity<MenuMark>, cx: &mut Context<PopupMenu>) {
    let (menu, mark) = (cx.entity_id(), mark.downgrade());
    set(&mark, cx, |m| m.0 = Some(menu));
    // A menu opened in its place meanwhile has the mark now.
    let close = move |mark: &WeakEntity<MenuMark>, cx: &mut App| {
        set(mark, cx, |m| m.0 = m.0.filter(|open| *open != menu));
    };
    let dismissed = mark.clone();
    cx.subscribe_self(move |_, _: &DismissEvent, cx| close(&dismissed, cx))
        .detach();
    cx.on_release(move |_, cx| close(&mark, cx)).detach();
}

fn set(mark: &WeakEntity<MenuMark>, cx: &mut App, change: impl FnOnce(&mut MenuMark)) {
    mark.update(cx, |m, cx| {
        change(m);
        cx.notify();
    })
    .ok();
}
