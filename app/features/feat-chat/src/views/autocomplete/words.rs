//! What the list says beside a command and a person.

use std::sync::Arc;

use gpui::SharedString;
use owncord_client::types::RoleRow;
use owncord_ui::{Key, Text};
use owncord_viewmodel::member_list::Member;
use owncord_viewmodel::slash::SlashCommand;

/// What a command does, in one line.
pub(super) fn command_hint(command: SlashCommand) -> Key {
    match command {
        SlashCommand::Shrug => Key::SlashShrug,
        SlashCommand::Tableflip => Key::SlashTableflip,
        SlashCommand::Unflip => Key::SlashUnflip,
        SlashCommand::Spoiler => Key::SlashSpoiler,
        SlashCommand::Me => Key::SlashMe,
    }
}

/// The grey words beside a person: their role, and their username when the
/// list shows another name.
pub(super) fn user_detail(
    label: &str,
    username: &str,
    member: Option<&Member>,
    roles: &[Arc<RoleRow>],
) -> Option<SharedString> {
    let held = |r: &&Arc<RoleRow>| member.is_some_and(|m| m.row.role_ids.contains(&r.id));
    let role = roles.iter().filter(held).max_by_key(|r| r.position);
    let role = role.map(|r| SharedString::from(r.name.to_string()));
    if label == username {
        return role;
    }
    let Some(role) = role else {
        return Some(format!("@{username}").into());
    };
    let text = Text::new(Key::AcUserDetail).arg("username", username.to_owned());
    Some(text.arg("role", role).resolve())
}
