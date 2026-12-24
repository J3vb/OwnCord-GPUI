//! The menu of a person: a right click on their row in a list.

use std::rc::Rc;

use gpui::{App, Bounds, WeakEntity, Window};
use owncord_services::{Person, people_chat};
use owncord_ui::kit::{IconName, MenuWrap};
use owncord_ui::{Key, MenuItem, Text, UserText, toast};

use crate::home::{self, at_home};
use crate::layer::{Profiles, is_me, member, offline, talk_off};

/// The entries for `person`; nothing for somebody not on the server's list.
pub(crate) fn items(profiles: &WeakEntity<Profiles>, person: Person, cx: &App) -> Vec<MenuItem> {
    let Some(this) = profiles.upgrade() else {
        return Vec::new();
    };
    let this = this.read(cx);
    let m = this.models.read(cx);
    let Some(row) = member(m, person, cx) else {
        return Vec::new();
    };
    let me = is_me(m, person, cx);
    let run = |f: fn(&mut Profiles, Person, &mut Window, &mut gpui::Context<Profiles>)| {
        let profiles = profiles.clone();
        move |window: &mut Window, cx: &mut App| {
            let p = profiles.clone();
            at_home(&profiles, person.session, window, cx, move |window, cx| {
                drop(p.update(cx, |p, cx| f(p, person, window, cx)));
            });
        }
    };
    let card = profiles.clone();
    let mut items = vec![
        MenuItem::header(
            Text::new(Key::PersonMenu),
            UserText::new(row.name.to_string()),
        ),
        MenuItem::new(Text::new(Key::PersonOpenProfile), move |window, cx| {
            let at = Bounds::new(window.mouse_position(), gpui::Size::default());
            home::open(&card, person, at, window, cx);
        })
        .icon(IconName::User),
    ];
    let chat = people_chat(cx);
    let can_mention = chat.as_ref().is_some_and(|c| c.can_mention(person, cx));
    items.push(
        MenuItem::new(Text::new(Key::PersonMention), run(Profiles::mention))
            .icon(IconName::AtSign)
            .detail((!can_mention).then(|| Text::new(Key::PersonMentionOff).resolve()))
            .disabled(!can_mention),
    );
    let unless = |off: Option<Key>, item: MenuItem| {
        item.detail(off.map(|key| Text::new(key).resolve()))
            .disabled(off.is_some())
    };
    if !me {
        let off = talk_off(m, person, cx);
        items.push(unless(
            off,
            MenuItem::new(Text::new(Key::PersonMessage), run(Profiles::message))
                .icon(IconName::Send),
        ));
        items.push(unless(
            off,
            MenuItem::new(Text::new(Key::PersonCall), run(Profiles::call)).icon(IconName::Phone),
        ));
        items.extend(chat.clone().and_then(|chat| {
            let tree = m.tree_of(person.session, cx)?;
            let channel = *tree.voice_places().get(&person.user)?;
            let room = UserText::new(tree.channel(channel)?.name.to_string()).0;
            let there = m.voice.read(cx).place() == Some((person.session, channel));
            (!there).then(|| {
                let label = Text::new(Key::PersonJoin).arg("room", room);
                MenuItem::new(label, move |_, cx| chat.join_room(channel, cx))
                    .icon(IconName::Volume2)
            })
        }));
    }
    if !me {
        // Their dialogs open over the main window.
        let home = profiles.clone();
        let there: MenuWrap = Rc::new(move |run, window, cx| {
            let run = Rc::clone(run);
            at_home(&home, person.session, window, cx, move |w, cx| run(w, cx));
        });
        let moderate = this.actions.moderate(person, &this.overlay, cx);
        let mut moderate: Vec<MenuItem> = moderate.into_iter().map(|i| i.through(&there)).collect();
        let roles = this.actions.roles(person, cx);
        if !roles.is_empty() {
            let roles = MenuItem::submenu(Text::new(Key::PersonRoles), roles);
            moderate.push(roles.icon(IconName::Shield));
        }
        let voice = chat.map_or_else(Vec::new, |chat| chat.voice_items(person, cx));
        for group in [moderate, voice] {
            if !group.is_empty() {
                items.push(MenuItem::separator());
                items.extend(group);
            }
        }
    }
    items.push(MenuItem::separator());
    if this.actions.developer_mode() {
        items.push(
            MenuItem::new(Text::new(Key::PersonCopyId), move |_, cx| {
                toast::copy(person.user.to_string(), Key::ToastUserIdCopied, cx);
            })
            .icon(IconName::Copy),
        );
    }
    if me {
        let edit = run(|p, _, window, cx| p.edit_own(window, cx));
        items.push(MenuItem::new(Text::new(Key::EditProfile), edit).icon(IconName::Pencil));
    } else {
        let blocked = (m.blocks.read(cx)).is_blocked(person.session, person.user);
        let key = if blocked {
            Key::PersonUnblock
        } else {
            Key::PersonBlock
        };
        let item = MenuItem::new(Text::new(key), run(Profiles::toggle_block)).icon(IconName::Ban);
        let item = if blocked { item } else { item.danger() };
        items.push(unless(offline(m, person, cx), item));
    }
    items
}
