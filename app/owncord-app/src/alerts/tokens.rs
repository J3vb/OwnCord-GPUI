//! The mentions and times in a notification's text, in words.

use owncord_client::notify::{AlertView as _, RunKind};
use owncord_ui::text::{Key, Text};
use owncord_ui::timestamp_text;
use owncord_viewmodel::now_unix;

use super::view::ModelView;

/// What `token` reads as; `None` when its own text says it.
pub(super) fn text(view: &ModelView<'_>, token: &RunKind) -> Option<String> {
    let or = |name: Option<String>, unknown| match name {
        Some(name) => format!("@{name}"),
        None => Text::new(unknown).resolve().to_string(),
    };
    Some(match token {
        RunKind::UserMention(id) => {
            let name = id.and_then(|id| view.user_name(id));
            or(name, Key::MentionUnknownUser)
        }
        RunKind::RoleMention(id) => {
            let mut roles = view.members.iter().flat_map(|m| m.roles());
            let role = id.and_then(|id| roles.find(|r| r.id == id));
            or(role.map(|r| r.name.to_string()), Key::MentionDeletedRole)
        }
        RunKind::Timestamp { unix, style } => {
            let (m, cx) = (view.models, view.cx);
            timestamp_text(*unix, *style, m.tz(), m.times.read(cx), now_unix()).to_string()
        }
        _ => return None,
    })
}
