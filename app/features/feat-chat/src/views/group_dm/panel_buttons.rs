//! The buttons of the group's member panel.

use gpui::{
    Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, WeakEntity, div,
};
use owncord_client::types::UserId;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, Key, Text};

use crate::views::shell::ServerShell;

/// The "…" button on another member's row, for the owner.
pub(super) fn member_actions(
    shell: &WeakEntity<ServerShell>,
    i: usize,
    user: UserId,
    name: &SharedString,
) -> Div {
    let shell = shell.clone();
    let button = Button::icon(
        ("group-member-actions", i),
        IconName::Ellipsis,
        Text::new(Key::GroupMoreActions).arg("name", name.clone()),
    )
    .small()
    .with_menu_from(move |cx| {
        shell
            .upgrade()
            .map(|s| s.read(cx).group_member_menu(&shell, user, cx))
            .unwrap_or_default()
    });
    div()
        .debug_selector(move || format!("group-member-actions-{}", user.get()))
        .flex_none()
        .child(button)
}

pub(super) fn add_button(shell: &WeakEntity<ServerShell>) -> Div {
    let shell = shell.clone();
    div().debug_selector(|| "group-add-people".into()).child(
        Button::new(
            "group-add-people",
            ButtonKind::Secondary,
            Text::new(Key::GroupAddPeople),
        )
        .small()
        .on_click(move |window, cx| {
            drop(shell.update(cx, |s, cx| s.open_add_people(window, cx)));
        }),
    )
}
