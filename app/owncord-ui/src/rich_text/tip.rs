//! What hovering a part of a message says.

use gpui::SharedString;
use owncord_text::{LinkForm, RichText, Run, RunKind, TimestampStyle};

use super::{Resolve, RichAction, user_text};
use crate::components::body_text;
use crate::text::{Key, Text};

/// What hovering a run says, where that is more than the run shows: the
/// address behind a link's words, a member's username, the full date.
pub(super) fn of(
    rich: &RichText,
    run: &Run,
    shown: &str,
    action: Option<&RichAction>,
    r: &dyn Resolve,
) -> Option<SharedString> {
    let link = run.link.and_then(|ix| rich.links().get(ix as usize));
    if let Some(link) = link.filter(|l| l.form == LinkForm::Masked) {
        return Some(body_text(&link.target));
    }
    let to = |key, id| {
        // The words have the sign.
        let name = |label: SharedString| label.trim_start_matches('#').to_owned();
        r.channel_label(id)
            .map(|label| Text::new(key).arg("channel", name(label)).resolve())
    };
    match (&run.kind, action) {
        (RunKind::Timestamp { unix, .. }, _) => {
            Some(r.timestamp(*unix, TimestampStyle::LongDateTime))
        }
        (_, Some(RichAction::User(id))) => r
            .username(*id)
            .map(|name| user_text(format!("@{name}")))
            .filter(|name| **name != *shown),
        (_, Some(RichAction::Channel(id))) => to(Key::ChannelGoTo, *id),
        (_, Some(RichAction::Message { channel, .. })) => to(Key::MessageJumpIn, *channel),
        _ => None,
    }
}
