//! What the menus of a direct message offer about a person: the other one of
//! a 1:1 conversation, or somebody in a group.
//!
//! Which entries a conversation has is ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/direct-messages/dmContextMenu.ts`.

use gpui::App;
use owncord_client::types::UserId;
use owncord_services::{Person, person_menu};
use owncord_ui::kit::{IconName, MenuItem};
use owncord_ui::{Key, Text, toast};

use super::channel_menu::MenuSource;

/// The entries of a person's own menu that the conversation with them has.
const SHARED: [Key; 5] = [
    Key::PersonOpenProfile,
    Key::PersonCall,
    Key::PersonCopyId,
    Key::PersonBlock,
    Key::PersonUnblock,
];

impl MenuSource {
    /// The entries about `user`, whom a 1:1 conversation is with: Profile,
    /// Call, Copy user ID and Block, as their own menu has them. Somebody who
    /// left the server has no such menu, only an id.
    pub(super) fn partner(&self, user: UserId, cx: &App) -> Vec<MenuItem> {
        let session = self.session;
        let own = person_menu(Person { session, user }, cx);
        if own.is_empty() {
            let copy = || {
                MenuItem::new(Text::new(Key::PersonCopyId), move |_, cx| {
                    toast::copy(user.to_string(), Key::ToastUserIdCopied, cx);
                })
                .icon(IconName::Copy)
            };
            return self.chat.developer_mode().then(copy).into_iter().collect();
        }
        let labels = SHARED.map(|key| Text::new(key).resolve());
        // The heading is a name, which can be any word.
        let entry = |i: &MenuItem| i.is_enabled() || i.detail_text().is_some();
        (own.into_iter())
            .filter(|i| entry(i) && labels.iter().any(|l| l == i.label()))
            .collect()
    }
}

/// The menu of `person` in a group: their own, then what the owner may do.
pub(super) fn member_menu(person: Person, owner: Vec<MenuItem>, cx: &App) -> Vec<MenuItem> {
    let mut items = person_menu(person, cx);
    if !items.is_empty() && !owner.is_empty() {
        items.push(MenuItem::separator());
    }
    items.extend(owner);
    items
}
