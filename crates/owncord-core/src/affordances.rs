//! What may be done with a message: a rule the view asks before it offers it.

use crate::rows::{Byline, ChannelRow, MessageRow, RowState};
use owncord_proto::payloads::{ChannelKind, MessageKind};
use owncord_proto::{ChatMessageKind, UserId};

/// Which actions a message offers the viewer. Built from the channel's
/// verdicts (`can_send`, `can_react`, `can_delete_others`, `can_pin`), the
/// same predicates the server enforces; a verdict the server did not send
/// (an older server) never hides an action, the server still decides.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Affordances {
    /// Reply to it.
    pub reply: bool,
    /// Add a reaction.
    pub react: bool,
    /// Forward it: a message with text or files of its own.
    pub forward: bool,
    /// Edit it (the viewer's own messages only).
    pub edit: bool,
    /// Delete it.
    pub delete: bool,
    /// Pin or unpin it.
    pub pin: bool,
    /// Start a thread on it: a user message of a text channel that has
    /// none yet, where the viewer may post (whether the server has threads
    /// at all is the caller's to check).
    pub create_thread: bool,
    /// Copy its id: developer mode, which is the caller's to check.
    pub copy_id: bool,
    /// Mark it unread. Not in a thread, which shows no unread count yet.
    pub mark_unread: bool,
    /// Report it: somebody else's, and not one that was imported, which has
    /// no account behind it.
    pub report: bool,
}

/// The actions `row` offers `me`. `channel` is the row's channel, or for a
/// thread's row the thread's parent, whose verdicts hold in the thread (a
/// thread has none of its own); `None` for a DM, which
/// carries no verdicts: a participant may react and pin, and deletes only
/// their own messages. A sticker or a poll has no text to edit or forward,
/// and a forwarded message stays as it was written.
pub fn affordances(row: &MessageRow, channel: Option<&ChannelRow>, me: UserId) -> Affordances {
    if row.state != RowState::Delivered || row.server_id().is_none() {
        return Affordances::default();
    }
    let allowed = |v: Option<bool>| v != Some(false);
    let user_row = !row.is_server_row();
    let mine = row.author == me && row.byline == Byline::Member;
    let own = user_row && mine;
    let report = user_row && !mine && !matches!(row.byline, Byline::Imported { .. });
    let has_text = row.sticker.is_none() && row.poll.is_none();
    let may_edit = own && has_text && row.forward.is_none();
    // Of the server-written rows, only "pinned a message" and the welcome
    // row may be deleted, under the ordinary rule (as the server allows).
    let deletable = user_row
        || matches!(
            row.kind,
            Some(MessageKind::Known(
                ChatMessageKind::PinAdd | ChatMessageKind::MemberJoin
            ))
        );
    match channel {
        Some(c) => Affordances {
            reply: user_row && allowed(c.can_send),
            react: allowed(c.can_react),
            forward: user_row && has_text,
            edit: may_edit && allowed(c.can_send),
            delete: deletable && (mine || allowed(c.can_delete_others)),
            pin: user_row && allowed(c.can_pin),
            create_thread: user_row
                && allowed(c.can_send)
                && c.kind == ChannelKind::Text
                && row.thread.is_none(),
            copy_id: false,
            mark_unread: c.id == row.channel,
            report,
        },
        None => Affordances {
            reply: user_row,
            react: true,
            forward: user_row && has_text,
            edit: may_edit,
            delete: deletable && mine,
            pin: user_row,
            create_thread: false,
            copy_id: false,
            mark_unread: true,
            report,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::ChannelId;

    fn row(author: i64, kind: &str) -> MessageRow {
        let m: owncord_proto::payloads::ChatMessage = serde_json::from_str(&format!(
            r#"{{"id":9,"channel_id":1,"user":{{"id":{author},"username":"a"}},
                "content":"x","timestamp":"t"{kind}}}"#
        ))
        .unwrap();
        MessageRow::from_wire(&m)
    }

    fn channel(verdict: Option<bool>) -> ChannelRow {
        let c: owncord_proto::payloads::ReadyChannel = serde_json::from_value(
            serde_json::json!({"id": 1, "name": "c", "type": "text", "position": 0}),
        )
        .unwrap();
        let mut c = ChannelRow::from_wire(&c);
        c.can_send = verdict;
        c.can_react = verdict;
        c.can_delete_others = verdict;
        c.can_pin = verdict;
        c
    }

    #[test]
    fn verdicts_gate_actions_and_an_absent_verdict_hides_nothing() {
        let me = UserId::new(1).unwrap();
        let theirs = row(2, "");
        let none = affordances(&theirs, Some(&channel(Some(false))), me);
        // What touches this channel is off; a copy goes to another one.
        let the_rest = Affordances {
            mark_unread: true,
            report: true,
            forward: true,
            ..Affordances::default()
        };
        assert_eq!(none, the_rest);
        let mut parent = channel(None);
        parent.id = ChannelId::new(99).unwrap();
        assert!(!affordances(&theirs, Some(&parent), me).mark_unread);
        let all = affordances(&theirs, Some(&channel(None)), me);
        assert!(all.reply && all.react && all.delete && all.pin && !all.edit);
        assert!(all.create_thread);
        let mut started = row(2, "");
        started.thread = ChannelId::new(50);
        let started = affordances(&started, Some(&channel(None)), me);
        assert!(!started.create_thread, "one thread per message");
        let mut voice = channel(None);
        voice.kind = ChannelKind::Voice;
        assert!(!affordances(&theirs, Some(&voice), me).create_thread);
        let own = affordances(&row(1, ""), Some(&channel(Some(false))), me);
        assert!(!own.edit, "no edit where the viewer may not post");
        assert!(own.delete && !own.react && !own.pin && !own.report);
        let open = affordances(&row(1, ""), Some(&channel(None)), me);
        assert!(open.edit && open.delete);
        let dm = affordances(&theirs, None, me);
        assert!(dm.react && dm.pin && !dm.delete && !dm.edit && !dm.create_thread);
        let mut imported = row(2, "");
        imported.byline = Byline::Imported { color: None };
        assert!(dm.report && !affordances(&imported, None, me).report);
        let server_row = affordances(&row(1, r#","kind":"group_rename""#), None, me);
        assert!(!server_row.edit && !server_row.reply && !server_row.delete);
        let own_pin = affordances(&row(1, r#","kind":"pin_add""#), None, me);
        assert!(own_pin.delete && !own_pin.edit && !own_pin.reply);
        let their_pin = row(2, r#","kind":"pin_add""#);
        assert!(
            !affordances(&their_pin, None, me).delete,
            "a DM: own rows only"
        );
        assert!(affordances(&their_pin, Some(&channel(None)), me).delete);
        assert!(!affordances(&their_pin, Some(&channel(Some(false))), me).delete);
        let call = row(2, r#","kind":"call""#);
        assert!(
            !affordances(&call, Some(&channel(None)), me).delete,
            "a call log stays"
        );
        let mut echo = row(1, "");
        echo.state = RowState::Pending;
        assert_eq!(affordances(&echo, None, me), Affordances::default());
    }

    #[test]
    fn a_sticker_message_offers_no_edit() {
        let me = UserId::new(1).unwrap();
        let sticker = row(1, r#","sticker":{"id":3,"name":"Wave"}"#);
        for channel in [None, Some(channel(Some(true)))] {
            assert!(affordances(&row(1, ""), channel.as_ref(), me).edit);
            let a = affordances(&sticker, channel.as_ref(), me);
            assert!(!a.edit && !a.forward && a.delete && a.reply);
        }
    }

    #[test]
    fn a_forwarded_message_can_go_on_but_not_change() {
        let me = UserId::new(1).unwrap();
        let block = r#","forward":{"source_channel_id":5,"source_message_id":null,
            "source_timestamp":"2026-03-14T10:30:00Z"}"#;
        let copy = row(1, block);
        assert!(copy.forward.is_some());
        for channel in [None, Some(channel(Some(true)))] {
            let a = affordances(&copy, channel.as_ref(), me);
            assert!(!a.edit && a.forward && a.delete);
        }
        let join = row(1, r#","kind":"member_join""#);
        assert!(!affordances(&join, None, me).forward);
    }
}
