//! Message actions the user starts on a message (edit, delete, reactions,
//! pins) and their outcomes.
//!
//! The server answers `chat_edit`, `chat_delete` and the reaction frames
//! only with the broadcast that applies them, or with an `error` carrying
//! the request id. [`PendingActions`] matches either to the request so the
//! caller learns the outcome; a broadcast that never comes (the channel is
//! not subscribed, or the socket dropped) ends as
//! [`ActionOutcome::Unconfirmed`] and changes nothing.

use std::collections::HashMap;
use std::time::Duration;

use owncord_proto::payloads::{ChannelKind, MessageKind, ReactionAction, VoiceStateRow};
use owncord_proto::{ChannelId, ChatMessageKind, MessageId, RequestId, UserId, WsErrorCode};
use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::rows::{Byline, ChannelRow, MessageRow, RowState};

/// How long an action waits for its broadcast or refusal.
pub const ACTION_TIMEOUT: Duration = Duration::from_secs(10);

/// Most actions waiting at once; past this a new one is refused as
/// [`ActionOutcome::NotSent`] (the server allows 5 reactions a second).
pub const MAX_PENDING_ACTIONS: usize = 64;

/// What the user asked to do to one message.
#[derive(Clone, PartialEq, Eq)]
pub enum MessageAction {
    /// Replace the text of the viewer's own message.
    Edit {
        /// The new text (checked by the caller: not over the limit, not
        /// empty unless the message has attachments).
        content: String,
    },
    /// Delete it.
    Delete,
    /// Add (`Add`) or remove the viewer's reaction.
    React {
        /// A Unicode emoji or a custom `:shortcode:`.
        emoji: String,
        /// Add or remove.
        action: ReactionAction,
    },
    /// Pin or unpin it (REST).
    Pin {
        /// The new state.
        pinned: bool,
    },
    /// Make it and every later message unread again.
    MarkUnread,
}

impl std::fmt::Debug for MessageAction {
    /// Never the edited text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Edit { content } => f
                .debug_struct("Edit")
                .field("content_len", &content.len())
                .finish(),
            Self::Delete => f.write_str("Delete"),
            Self::React { emoji, action } => f
                .debug_struct("React")
                .field("emoji_len", &emoji.len())
                .field("action", action)
                .finish(),
            Self::Pin { pinned } => f.debug_struct("Pin").field("pinned", pinned).finish(),
            Self::MarkUnread => f.write_str("MarkUnread"),
        }
    }
}

/// What the user does about a DM call, or to somebody in a voice channel.
#[derive(Clone, PartialEq, Eq)]
pub enum CallAction {
    /// Ring the others of the DM the user is in the voice channel of. Held
    /// back while the server would refuse it as too soon.
    Ring {
        /// The DM.
        channel: ChannelId,
    },
    /// Do not pick up; the callers and the user's other devices are told.
    Decline {
        /// The DM.
        channel: ChannelId,
    },
    /// Stop the ring here: the user picked up (the join is the voice
    /// orchestrator's).
    Answered {
        /// The DM.
        channel: ChannelId,
    },
    /// Mute somebody for everyone, or lift it.
    Mute {
        /// Where the user sees them.
        channel: ChannelId,
        /// Whom.
        user: UserId,
        /// Mute or lift.
        muted: bool,
    },
    /// Deafen somebody (which mutes them too), or lift it.
    Deafen {
        /// Where the user sees them.
        channel: ChannelId,
        /// Whom.
        user: UserId,
        /// Deafen or lift.
        deafened: bool,
    },
    /// Move somebody to another voice channel.
    Move {
        /// Whom.
        user: UserId,
        /// Where to.
        to: ChannelId,
    },
    /// Take somebody out of voice.
    Disconnect {
        /// Whom.
        user: UserId,
    },
    /// Set the status line of the voice channel the user is in; empty
    /// clears it.
    Status {
        /// The voice channel.
        channel: ChannelId,
        /// The text, at most
        /// [`owncord_proto::payloads::MAX_VOICE_STATUS_CHARS`] characters.
        status: String,
    },
}

impl std::fmt::Debug for CallAction {
    /// Never the status text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Ring { .. } => "Ring",
            Self::Decline { .. } => "Decline",
            Self::Answered { .. } => "Answered",
            Self::Mute { .. } => "Mute",
            Self::Deafen { .. } => "Deafen",
            Self::Move { .. } => "Move",
            Self::Disconnect { .. } => "Disconnect",
            Self::Status { .. } => "Status",
        })
    }
}

/// How an action ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionOutcome {
    /// The server applied it.
    Done,
    /// The server refused it with this code (`None`: a code this build
    /// does not know, or a REST refusal of another kind).
    Refused(Option<WsErrorCode>),
    /// It was sent but no answer came in time; the message shows the
    /// server's state once one arrives.
    Unconfirmed,
    /// It was never sent: offline, the send queue was full, or too many
    /// actions are waiting.
    NotSent,
}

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

/// What a pending action waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Waits {
    Edit(MessageId),
    Delete(MessageId),
    React {
        channel: ChannelId,
        message: MessageId,
        emoji: String,
        action: ReactionAction,
        /// The window's number for the optimistic change.
        mark: Option<u64>,
    },
    /// Answered by a `read_state` whose pointer is before `message`.
    MarkUnread {
        channel: ChannelId,
        message: MessageId,
    },
    /// A thread create: answered by `thread_create_ok` or an `error`
    /// (`THREAD_EXISTS` names the thread that won).
    ThreadCreate,
    /// A thread update, a follow or a sidebar pin: answered by its `*_ok`
    /// or an `error`, both carrying the request id.
    Reply,
    /// A thread delete: answered by `thread_deleted`.
    ThreadDelete(ChannelId),
    /// A `call_ring`: only a refusal is answered.
    Ring(ChannelId),
    /// A voice moderation command or a channel status: answered by the
    /// broadcast that shows it.
    Call(CallAction),
}

#[derive(Debug)]
struct Pending {
    /// Order of sending: one broadcast answers the oldest match.
    seq: u64,
    waits: Waits,
    deadline: Instant,
    reply: oneshot::Sender<ActionOutcome>,
}

/// Actions written to the socket and waiting for their answer.
#[derive(Debug, Default)]
pub(crate) struct PendingActions {
    by_request: HashMap<RequestId, Pending>,
    next_seq: u64,
}

impl PendingActions {
    /// Room for one more.
    pub(crate) fn has_room(&self) -> bool {
        self.by_request.len() < MAX_PENDING_ACTIONS
    }

    pub(crate) fn add(
        &mut self,
        request: RequestId,
        waits: Waits,
        now: Instant,
        reply: oneshot::Sender<ActionOutcome>,
    ) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.by_request.insert(
            request,
            Pending {
                seq,
                waits,
                deadline: now + ACTION_TIMEOUT,
                reply,
            },
        );
    }

    /// Ends every waiting action `hit` matches.
    fn finish_all(&mut self, outcome: ActionOutcome, hit: impl Fn(&Waits) -> bool) {
        let done: Vec<RequestId> = self
            .by_request
            .iter()
            .filter(|(_, p)| hit(&p.waits))
            .map(|(r, _)| *r)
            .collect();
        for r in done {
            if let Some(p) = self.by_request.remove(&r) {
                let _ = p.reply.send(outcome);
            }
        }
    }

    /// Ends the oldest waiting action `hit` matches: one broadcast answers
    /// one request (the server applies a socket's frames in order).
    fn finish_oldest(&mut self, outcome: ActionOutcome, hit: impl Fn(&Waits) -> bool) {
        let oldest = self
            .by_request
            .iter()
            .filter(|(_, p)| hit(&p.waits))
            .min_by_key(|(_, p)| p.seq)
            .map(|(r, _)| *r);
        if let Some(p) = oldest.and_then(|r| self.by_request.remove(&r)) {
            let _ = p.reply.send(outcome);
        }
    }

    /// A `chat_edited` of `message` arrived. The server cleans the text,
    /// so it is not matched; the oldest edit waiting is the one applied.
    pub(crate) fn edited(&mut self, message: MessageId) {
        self.finish_oldest(ActionOutcome::Done, |w| *w == Waits::Edit(message));
    }

    /// `message` was deleted: its delete is done, and an edit of it will
    /// never be confirmed.
    pub(crate) fn deleted(&mut self, message: MessageId) {
        self.finish_all(ActionOutcome::Done, |w| *w == Waits::Delete(message));
        self.finish_all(ActionOutcome::Unconfirmed, |w| *w == Waits::Edit(message));
    }

    /// The viewer's own `reaction_update` arrived.
    pub(crate) fn reacted(&mut self, message: MessageId, emoji: &str, action: ReactionAction) {
        self.finish_oldest(ActionOutcome::Done, |w| {
            matches!(w, Waits::React { message: m, emoji: e, action: a, .. }
                if *m == message && e == emoji && *a == action)
        });
    }

    /// The newest reaction change of `message` with `emoji` still waiting.
    pub(crate) fn latest_react(&self, message: MessageId, emoji: &str) -> Option<ReactionAction> {
        self.by_request
            .values()
            .filter_map(|p| match &p.waits {
                Waits::React {
                    message: m,
                    emoji: e,
                    action,
                    ..
                } if *m == message && e == emoji => Some((p.seq, *action)),
                _ => None,
            })
            .max_by_key(|(seq, _)| *seq)
            .map(|(_, a)| a)
    }

    /// The direct reply to `request` arrived: its action is done. Returns
    /// whether it was one of ours.
    pub(crate) fn answered(&mut self, request: RequestId) -> bool {
        match self.by_request.remove(&request) {
            Some(p) => {
                let _ = p.reply.send(ActionOutcome::Done);
                true
            }
            None => false,
        }
    }

    /// A `read_state` of `channel` arrived. Returns whether it holds: with
    /// a mark-unread of the channel waiting, a pointer at or past its
    /// message is the answer to an older `mark_read`.
    pub(crate) fn read_moved(&mut self, channel: ChannelId, last_read: Option<MessageId>) -> bool {
        self.finish_all(ActionOutcome::Done, |w| {
            matches!(w, Waits::MarkUnread { channel: c, message }
                if *c == channel && last_read < Some(*message))
        });
        !self
            .by_request
            .values()
            .any(|p| matches!(p.waits, Waits::MarkUnread { channel: c, .. } if c == channel))
    }

    /// Thread `id` was deleted: its delete is done.
    pub(crate) fn thread_deleted(&mut self, id: ChannelId) {
        self.finish_all(ActionOutcome::Done, |w| *w == Waits::ThreadDelete(id));
    }

    /// A `voice_state` of `row.user_id` arrived: the mute, deafen or move it
    /// shows is done.
    pub(crate) fn voice_state_shown(&mut self, row: &VoiceStateRow) {
        self.finish_all(ActionOutcome::Done, |w| match w {
            Waits::Call(CallAction::Mute { user, muted, .. }) => {
                *user == row.user_id && *muted == row.server_muted
            }
            Waits::Call(CallAction::Deafen { user, deafened, .. }) => {
                *user == row.user_id && *deafened == row.server_deafened
            }
            // Not when they leave the old channel: somebody who is
            // reconnecting is taken out, and then the move is refused.
            Waits::Call(CallAction::Move { user, to }) => {
                *user == row.user_id && *to == row.channel_id
            }
            _ => false,
        });
    }

    /// `user` left a voice channel: a disconnect of them is done.
    pub(crate) fn voice_left(&mut self, user: UserId) {
        self.finish_all(
            ActionOutcome::Done,
            |w| matches!(w, Waits::Call(CallAction::Disconnect { user: u }) if *u == user),
        );
    }

    /// A `voice_channel_session` of `channel` arrived, with a status line
    /// this user set (`mine`) or without one (`None`). It answers the
    /// oldest change that fits; the server cleans the text, so that is not
    /// matched.
    pub(crate) fn voice_status_shown(&mut self, channel: ChannelId, mine: Option<bool>) {
        self.finish_oldest(ActionOutcome::Done, |w| match w {
            Waits::Call(CallAction::Status { channel: c, status }) => {
                *c == channel
                    && mine.map_or(status.trim().is_empty(), |m| m && !status.trim().is_empty())
            }
            _ => false,
        });
    }

    /// A reaction change of `message` with `emoji` is still waiting.
    pub(crate) fn reacting(&self, message: MessageId, emoji: &str) -> bool {
        self.by_request.values().any(|p| {
            matches!(&p.waits, Waits::React { message: m, emoji: e, .. }
                if *m == message && e == emoji)
        })
    }

    /// An `error` answered `request`: what it waited for, if it was ours.
    pub(crate) fn refused(
        &mut self,
        request: RequestId,
        code: Option<WsErrorCode>,
    ) -> Option<Waits> {
        let p = self.by_request.remove(&request)?;
        let _ = p.reply.send(ActionOutcome::Refused(code));
        Some(p.waits)
    }

    /// Ends the actions past their deadline as unconfirmed. Returns what
    /// they waited for.
    pub(crate) fn expire(&mut self, now: Instant) -> Vec<Waits> {
        let late: Vec<RequestId> = self
            .by_request
            .iter()
            .filter(|(_, p)| p.deadline <= now)
            .map(|(r, _)| *r)
            .collect();
        let mut out = Vec::new();
        for r in late {
            if let Some(p) = self.by_request.remove(&r) {
                // Only a refusal answers a ring.
                let _ = p.reply.send(match p.waits {
                    Waits::Ring(_) => ActionOutcome::Done,
                    _ => ActionOutcome::Unconfirmed,
                });
                out.push(p.waits);
            }
        }
        out
    }

    /// The socket closed: no answer can come for anything written to it.
    /// Returns what the actions waited for.
    pub(crate) fn connection_lost(&mut self) -> Vec<Waits> {
        self.by_request
            .drain()
            .map(|(_, p)| {
                let _ = p.reply.send(ActionOutcome::Unconfirmed);
                p.waits
            })
            .collect()
    }

    /// The earliest deadline.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.by_request.values().map(|p| p.deadline).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rid(n: u8) -> RequestId {
        RequestId::from_random_bytes([n; 16])
    }

    fn mid(n: i64) -> MessageId {
        MessageId::new(n).unwrap()
    }

    #[test]
    fn a_broadcast_a_refusal_and_the_deadline_each_end_their_action() {
        let mut p = PendingActions::default();
        let now = Instant::now();
        let (tx1, mut rx1) = oneshot::channel();
        let (tx2, mut rx2) = oneshot::channel();
        let (tx3, mut rx3) = oneshot::channel();
        p.add(rid(1), Waits::Edit(mid(5)), now, tx1);
        p.add(rid(2), Waits::Delete(mid(6)), now, tx2);
        p.add(rid(3), Waits::Edit(mid(7)), now, tx3);
        p.edited(mid(5));
        assert_eq!(rx1.try_recv(), Ok(ActionOutcome::Done));
        assert_eq!(
            p.refused(rid(2), Some(WsErrorCode::Forbidden)),
            Some(Waits::Delete(mid(6)))
        );
        assert_eq!(
            rx2.try_recv(),
            Ok(ActionOutcome::Refused(Some(WsErrorCode::Forbidden)))
        );
        assert_eq!(p.next_deadline(), Some(now + ACTION_TIMEOUT));
        assert_eq!(p.expire(now + ACTION_TIMEOUT), vec![Waits::Edit(mid(7))]);
        assert_eq!(rx3.try_recv(), Ok(ActionOutcome::Unconfirmed));
        assert!(p.refused(rid(3), None).is_none());
    }

    #[test]
    fn one_broadcast_answers_only_the_oldest_matching_request() {
        let mut p = PendingActions::default();
        let now = Instant::now();
        let react = |action| Waits::React {
            channel: ChannelId::new(1).unwrap(),
            message: mid(5),
            emoji: "👍".into(),
            action,
            mark: None,
        };
        let (tx1, mut rx1) = oneshot::channel();
        let (tx2, mut rx2) = oneshot::channel();
        let (tx3, mut rx3) = oneshot::channel();
        p.add(rid(1), react(ReactionAction::Add), now, tx1);
        p.add(rid(2), react(ReactionAction::Remove), now, tx2);
        p.add(rid(3), react(ReactionAction::Add), now, tx3);
        assert_eq!(p.latest_react(mid(5), "👍"), Some(ReactionAction::Add));
        p.reacted(mid(5), "👍", ReactionAction::Add);
        assert_eq!(rx1.try_recv(), Ok(ActionOutcome::Done));
        assert_eq!(p.latest_react(mid(5), "👍"), Some(ReactionAction::Add));
        assert!(rx3.try_recv().is_err(), "the second add still waits");
        assert!(p.reacting(mid(5), "👍"));
        assert_eq!(p.refused(rid(3), None), Some(react(ReactionAction::Add)));
        assert_eq!(rx3.try_recv(), Ok(ActionOutcome::Refused(None)));
        // Only the remove waits now: it is the latest intent, whatever an
        // older echo did to the row.
        assert_eq!(p.latest_react(mid(5), "👍"), Some(ReactionAction::Remove));
        assert_eq!(p.connection_lost(), vec![react(ReactionAction::Remove)]);
        assert_eq!(p.latest_react(mid(5), "👍"), None);
        assert_eq!(rx2.try_recv(), Ok(ActionOutcome::Unconfirmed));

        // Two edits in flight: the first broadcast answers the first edit
        // only, so a refusal of the second still reaches its caller.
        let (tx4, mut rx4) = oneshot::channel();
        let (tx5, mut rx5) = oneshot::channel();
        p.add(rid(4), Waits::Edit(mid(5)), now, tx4);
        p.add(rid(5), Waits::Edit(mid(5)), now, tx5);
        p.edited(mid(5));
        assert_eq!(rx4.try_recv(), Ok(ActionOutcome::Done));
        assert!(rx5.try_recv().is_err());
        assert_eq!(p.refused(rid(5), None), Some(Waits::Edit(mid(5))));
    }

    /// Edge case: two status changes in flight, and somebody else's between.
    #[test]
    fn a_status_line_answers_only_the_change_it_shows() {
        let mut p = PendingActions::default();
        let (now, room) = (Instant::now(), ChannelId::new(1).unwrap());
        let status = |text: &str| {
            Waits::Call(CallAction::Status {
                channel: room,
                status: text.into(),
            })
        };
        let (tx1, mut rx1) = oneshot::channel();
        let (tx2, mut rx2) = oneshot::channel();
        let (tx3, mut rx3) = oneshot::channel();
        p.add(rid(1), status("raid"), now, tx1);
        p.add(rid(2), status("break"), now, tx2);
        p.add(rid(3), status(" "), now, tx3);
        p.voice_status_shown(room, Some(false));
        assert!(rx1.try_recv().is_err(), "somebody else's");
        p.voice_status_shown(room, Some(true));
        assert_eq!(rx1.try_recv(), Ok(ActionOutcome::Done));
        assert!(rx2.try_recv().is_err());
        assert_eq!(p.refused(rid(2), None), Some(status("break")));
        assert_eq!(rx2.try_recv(), Ok(ActionOutcome::Refused(None)));
        p.voice_status_shown(room, None);
        assert_eq!(rx3.try_recv(), Ok(ActionOutcome::Done));
    }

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
    fn a_delete_leaves_an_edit_of_the_same_message_unconfirmed() {
        let mut p = PendingActions::default();
        let (tx1, mut rx1) = oneshot::channel();
        let (tx2, mut rx2) = oneshot::channel();
        p.add(rid(1), Waits::Edit(mid(5)), Instant::now(), tx1);
        p.add(rid(2), Waits::Delete(mid(5)), Instant::now(), tx2);
        p.deleted(mid(5));
        assert_eq!(rx1.try_recv(), Ok(ActionOutcome::Unconfirmed));
        assert_eq!(rx2.try_recv(), Ok(ActionOutcome::Done));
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
