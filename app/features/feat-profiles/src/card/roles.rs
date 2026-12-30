//! The roles on a profile card: a chip for each, a cross on those the viewer
//! may take, and the list of those they may give.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/moderation/roleAssignment.ts`.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    div, px,
};
use owncord_client::types::RoleRow;
use owncord_ui::kit::IconName;
use owncord_ui::theme::{ThemeTokens, parse_hex};
use owncord_ui::{Button, Key, MenuItem, Text, UserText};
use owncord_viewmodel::{Member, MemberList};

use super::ProfileCard;

impl ProfileCard {
    /// The roles they have, and what changes them. Nothing when neither.
    pub(super) fn roles(
        &self,
        member: &Member,
        list: &MemberList,
        t: &ThemeTokens,
        cx: &App,
    ) -> Option<AnyElement> {
        let held = held(member, list);
        let choices = self.actions.roles(self.person, cx);
        let chips: Vec<Div> = (held.iter())
            .map(|role| {
                let take = (choices.iter())
                    .find(|(id, has, _)| *has && *id == role.id)
                    .filter(|_| held.len() > 1)
                    .map(|(_, _, item)| item.clone());
                self.chip(role, take, t, cx)
            })
            .collect();
        let (actions, person) = (Rc::clone(&self.actions), self.person);
        let add = Button::tool(
            "profile-role-add-button",
            IconName::Plus,
            Text::new(Key::PersonChangeRoles),
            (24., 12.),
            cx,
        )
        .outlined(false, cx);
        let give = self.menu(
            "profile-role-add",
            add,
            move |cx| {
                let choices = actions.roles(person, cx).into_iter();
                choices
                    .filter_map(|(_, has, item)| (!has).then_some(item))
                    .collect::<Vec<MenuItem>>()
            },
            cx,
        );
        (!chips.is_empty() || give.is_some()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .children(chips)
                .children(give)
                .into_any_element()
        })
    }

    fn chip(&self, role: &RoleRow, take: Option<MenuItem>, t: &ThemeTokens, cx: &App) -> Div {
        let c = t.colors;
        let color = role.color.as_deref().and_then(parse_hex);
        let name = UserText::new(role.name.to_string()).0;
        let cross = take.map(|item| {
            let label = Text::new(Key::PersonRemoveRole).arg("role", name.clone());
            let id = format!("profile-role-take-{}", role.id.get());
            let button = Button::tool(
                gpui::SharedString::from(id),
                IconName::X,
                label,
                (16., 10.),
                cx,
            )
            .on_click(move |window, cx| item.activate(window, cx));
            div()
                .debug_selector(|| "profile-role-take".into())
                .child(button)
        });
        div()
            .max_w_full()
            .min_h(px(24.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border_strong)
            .text_size(t.text.xs)
            .child(
                div()
                    .flex_none()
                    .size(px(8.))
                    .rounded_full()
                    .bg(color.unwrap_or(c.text_muted)),
            )
            .child(div().truncate().child(name))
            .children(cross)
    }
}

/// The roles of `member`, the highest first; the top role by its name when
/// the list of their roles is not known.
fn held<'a>(member: &Member, list: &'a MemberList) -> Vec<&'a RoleRow> {
    let mut held: Vec<&RoleRow> = (list.roles().iter())
        .filter(|r| member.row.role_ids.contains(&r.id))
        .map(|r| &**r)
        .collect();
    if held.is_empty() {
        held = (list.roles().iter())
            .filter(|r| r.name.eq_ignore_ascii_case(&member.row.top_role))
            .map(|r| &**r)
            .collect();
    }
    held.sort_by_key(|r| std::cmp::Reverse(r.position));
    held
}
