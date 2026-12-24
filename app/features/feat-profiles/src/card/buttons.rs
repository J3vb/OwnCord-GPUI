//! The buttons of a profile: its menus and what the viewer can do with the
//! person.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_services::people_chat;
use owncord_ui::kit::{IconName, MenuSide, tooltip};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Button, ButtonKind, Key, MenuHandler, MenuItem, Text};
use owncord_viewmodel::{Member, MemberList};

use super::rows::role_chips;
use super::{ProfileCard, Shape};
use crate::layer::{Profiles, is_me, offline, talk_off};

impl ProfileCard {
    /// `button` opens the menu `items` builds; nothing when that is empty
    /// now, and in the panel (UI-121).
    fn menu(
        &self,
        id: &'static str,
        button: Button,
        items: impl Fn(&App) -> Vec<MenuItem> + 'static,
        cx: &App,
    ) -> Option<AnyElement> {
        let open = Rc::clone(&self.menu_open);
        let closed = move |open: &Cell<_>| {
            if open.get() == Some(id) {
                open.set(None);
            }
        };
        if matches!(self.shape, Shape::Panel(_)) {
            return None;
        }
        if items(cx).is_empty() {
            // Its menu went with it.
            closed(&open);
            return None;
        }
        let toggled = move |on, _: &mut Window, _: &mut App| {
            if on {
                open.set(Some(id));
            } else {
                closed(&open);
            }
        };
        let button = button.with_menu_at(MenuSide::Below, items, toggled);
        let named = div().debug_selector(move || id.into());
        Some(named.child(button).into_any_element())
    }

    /// The roles they have, and the menu that changes them.
    pub(super) fn roles(
        &self,
        member: &Member,
        list: &MemberList,
        t: &ThemeTokens,
        cx: &App,
    ) -> Option<AnyElement> {
        let chips = role_chips(member, list, t);
        let (actions, person) = (Rc::clone(&self.actions), self.person);
        let label = Text::new(Key::PersonChangeRoles);
        let button = Button::icon("profile-roles-button", IconName::Plus, label);
        let change = self.menu(
            "profile-roles",
            button,
            move |cx| actions.roles(person, cx),
            cx,
        );
        (!chips.is_empty() || change.is_some()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .children(chips)
                .children(change)
                .into_any_element()
        })
    }

    /// Reporting and moderating them, also in voice; the card closes for a
    /// window.
    pub(super) fn more(&self, cx: &App) -> Option<AnyElement> {
        let (actions, person) = (Rc::clone(&self.actions), self.person);
        let (layer, overlay) = (self.layer.clone(), self.overlay.clone());
        let close: MenuHandler =
            Rc::new(move |window, cx| drop(layer.update(cx, |l, cx| l.close(window, cx))));
        let items = move |cx: &App| {
            let items = actions.moderate(person, &overlay, cx).into_iter();
            let mut items: Vec<_> = items.map(|i| i.after(&close)).collect();
            // These open no window, so the card stays.
            let voice = people_chat(cx).map_or_else(Vec::new, |c| c.voice_items(person, cx));
            if !items.is_empty() && !voice.is_empty() {
                items.push(MenuItem::separator());
            }
            items.extend(voice);
            items
        };
        let label = Text::new(Key::PersonMore);
        let button = Button::icon("profile-more-button", IconName::Ellipsis, label);
        self.menu("profile-more", button, items, cx)
    }

    /// The buttons under a profile: what the viewer can do with this person.
    pub(super) fn actions(&self, cx: &App) -> Div {
        let m = self.models.read(cx);
        let row = div().flex().items_center().gap(px(6.));
        let shown = |id: &'static str, why: Option<Key>, button: Button| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .when_some(why, |d, why| d.tooltip(tooltip(Text::new(why).resolve())))
                .child(button.disabled(why.is_some()))
        };
        if is_me(m, self.person, cx) {
            let edit = Button::new(
                "profile-edit-button",
                ButtonKind::Secondary,
                Text::new(Key::EditProfile),
            )
            .leading_icon(IconName::Pencil)
            .on_click(self.on(|l, _, window, cx| l.edit_own(window, cx)));
            return row.child(shown("profile-edit", None, edit));
        }
        let blocked = (m.blocks.read(cx)).is_blocked(self.person.session, self.person.user);
        let block = Text::new(if blocked {
            Key::PersonUnblock
        } else {
            Key::PersonBlock
        });
        let offline = offline(m, self.person, cx);
        // Beside the direct message itself, writing and calling are there.
        if matches!(self.shape, Shape::Panel(_)) {
            let block = Button::new("profile-block-button", ButtonKind::Secondary, block)
                .leading_icon(IconName::Ban)
                .on_click(self.on(Profiles::toggle_block));
            return row.child(shown("profile-block", offline, block));
        }
        let off = talk_off(m, self.person, cx);
        let mention_off = people_chat(cx)
            .is_none_or(|chat| !chat.can_mention(self.person, cx))
            .then_some(Key::PersonMentionOff);
        row.child(shown(
            "profile-message",
            off,
            Button::new(
                "profile-message-button",
                ButtonKind::Primary,
                Text::new(Key::PersonMessage),
            )
            .leading_icon(IconName::Send)
            .on_click(self.on(Profiles::message)),
        ))
        .child(shown(
            "profile-call",
            off,
            Button::new(
                "profile-call-button",
                ButtonKind::Secondary,
                Text::new(Key::PersonCall),
            )
            .leading_icon(IconName::Phone)
            .on_click(self.on(Profiles::call)),
        ))
        .child(div().flex_1())
        .child(shown(
            "profile-mention",
            mention_off,
            Button::icon(
                "profile-mention-button",
                IconName::AtSign,
                Text::new(Key::PersonMention),
            )
            .on_click(self.on(Profiles::mention)),
        ))
        .child(shown(
            "profile-block",
            offline,
            Button::icon("profile-block-button", IconName::Ban, block)
                .on_click(self.on(Profiles::toggle_block)),
        ))
    }
}
