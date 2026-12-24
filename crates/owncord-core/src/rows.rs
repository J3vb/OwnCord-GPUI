//! Immutable rows shared by the reducer and the view models as `Arc`s
//! (section 4.1, D-10). A delta carries rows, never bare ids, so the UI
//! never reads state newer than the delta (section 4.4).

use std::sync::Arc;

use owncord_text::{PlainTextLimits, RichText, sanitize_plain};

mod call;
mod channel;
mod dm;
mod dm_request;
mod forum;
mod link_cards;
mod member;
mod message;
mod moderation;
mod poll;
mod reply;
mod server;
mod thread;

pub use call::{AnsweredCall, CallsView, IncomingCall, OutgoingCall, RingPhase, VoiceRoom};
pub use channel::{CategoryRow, ChannelRow, UNREAD_CAP, UnreadRow, VoiceRules};
pub use dm::{DmPeer, DmRow};
pub use dm_request::{InboxState, RequestPreview, RequestRow, RequestSender};
pub use forum::{ForumBoard, ForumSort, ForumTag, Opening, PostRank, PostRow, has_a_tag};
pub use link_cards::{CardOffer, LinkCards};
pub use member::{
    GameActivity, ListeningActivity, MemberRow, MemberTimeout, PresenceRow, RoleRow, StatusTimer,
};
pub use message::{
    Byline, FailReason, MAX_ROW_ATTACHMENTS, MAX_ROW_MENTIONS, MAX_ROW_REACTIONS, Mentions,
    MessageKey, MessageRow, Reaction, RowState,
};
pub use moderation::ModerationChanges;
pub use poll::{PollAnswerRow, PollRow, TimeLeft};
pub use reply::{REPLY_SNIPPET_CHARS, ReplyRef, ReplySnippet};
pub(crate) use server::welcome;
pub use server::{DEFAULT_MAX_UPLOAD_BYTES, EmojiRow, ServerPolicies, StickerRow};
pub use thread::{ThreadRights, ThreadRow};

/// Parses message markup for a row: the one place rows get their
/// [`RichText`]. Runs on the tokio side only (section 8); the first call
/// in a process compiles the token patterns (G-282), which
/// [`warm_markup`] does ahead of the first message.
pub fn rich_of(content: &str) -> Arc<RichText> {
    Arc::new(owncord_text::parse(content))
}

/// The start of the message `content` as a reply quotes it: its first
/// [`REPLY_SNIPPET_CHARS`] characters, where the server cuts it too. What it
/// hides stays hidden.
fn reply_text(content: &str) -> Arc<RichText> {
    if is_sticker_text(content) {
        return Arc::new(RichText::plain(content));
    }
    let cut: String = content.chars().take(REPLY_SNIPPET_CHARS).collect();
    Arc::new(owncord_text::parse_cut(&cut, REPLY_SNIPPET_CHARS))
}

/// Whether `content` is what the server writes as the text of a sticker
/// message, `[Sticker: name]`. The name is no markup, also when it is
/// `_wave_`: it has 2 to 30 letters, digits, spaces, `_` and `-`.
pub fn is_sticker_text(content: &str) -> bool {
    let name = |s: &str| {
        (2..=30).contains(&s.len())
            && (s.bytes()).all(|b| b.is_ascii_alphanumeric() || b" _-".contains(&b))
    };
    (content.strip_prefix("[Sticker: "))
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(name)
}

/// Parses a sample that touches every token pattern, so the first real
/// message does not pay for compiling them (G-282). Call it on a worker.
pub fn warm_markup() {
    let _ = owncord_text::parse(WARM_SAMPLE);
}

const WARM_SAMPLE: &str = "**a** <@1> <@&2> @b #c :d: <t:0:R> https://e.example \
owncord://message/1/2 owncord://invite/f @everyone @here `g` ||h||\n> i\n- j\n# k";

/// A name from the server as it may be drawn: one line, capped, without
/// direction overrides or stacked marks (NET-6, REN-6).
pub(crate) fn clean_name(s: &str) -> Arc<str> {
    Arc::from(&*sanitize_plain(s, PlainTextLimits::NAME))
}

/// The first `most` of a list from the server.
pub(crate) fn capped<T: Clone>(list: &[T], most: usize) -> Arc<[T]> {
    list.get(..most).unwrap_or(list).into()
}

#[cfg(test)]
mod tests {
    use owncord_proto::payloads::ChatMessage;
    use owncord_proto::{RoleId, UserId};

    use super::*;

    pub(super) fn row(extra: &str) -> MessageRow {
        let m: ChatMessage = serde_json::from_str(&format!(
            r#"{{"id":1,"channel_id":1,"user":{{"id":9,"username":"hidden","display_name":"Hidden"}},
                "content":"x","timestamp":"t"{extra}}}"#
        ))
        .unwrap();
        MessageRow::from_wire(&m)
    }

    #[test]
    fn server_names_are_cleaned_where_rows_are_built() {
        let old = row(r#","imported_author":{"name":"a\u202eb\nc"}"#);
        assert_eq!(&*old.author_name, "ab c");
        let hook = row(&format!(
            r#","webhook_author":{{"name":"{}"}}"#,
            "n".repeat(500)
        ));
        assert_eq!(hook.author_name.chars().count(), 128);

        let member = MemberRow::new(UserId::new(1).unwrap(), "handle")
            .with_display_name(Some("\u{3164}\u{202E}"));
        assert_eq!(&*member.name, "handle");
        assert_eq!(
            &*RoleRow::new(RoleId::new(1).unwrap(), "x\u{2067}y", 0).name,
            "xy"
        );
    }
}
