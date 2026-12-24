//! A message as the view shows it: its key, state, author, reactions and mentions.

use super::*;
use owncord_proto::payloads::{
    Attachment, CallLog, ChatMessage, GroupEvent, ImportedAuthor, MessageForward, MessageKind,
    MessageSticker, ReactionAction, WebhookAuthor,
};
use owncord_proto::{ChannelId, ClientMessageId, MessageId, RoleId, UserId, WsErrorCode};
use owncord_text::RichText;
use std::fmt;
use std::sync::Arc;

/// The key of a message row: a server id, or the `client_message_id` of a
/// local echo until it is reconciled (section 4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MessageKey {
    /// A stored message.
    Server(MessageId),
    /// A local echo owned by the outbox.
    Local(ClientMessageId),
}

/// Why a local echo failed (section 4.6). A failed echo stays reconcilable
/// and keeps its text for Retry, copy or discard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailReason {
    /// No acknowledgement within 15 s.
    Timeout,
    /// The server refused it with this code (`None`: a code this build does
    /// not know).
    Refused(Option<WsErrorCode>),
    /// Left from the last run of the app: never sent again by itself.
    Recovered,
    /// The id is older than the retry window: it is never re-minted, so the
    /// text can only be copied or discarded.
    Expired,
    /// A file of the message did not upload; nothing was sent.
    UploadFailed,
    /// The user cancelled the uploads of the message; nothing was sent.
    UploadCancelled,
}

/// Delivery state of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    /// A stored server message.
    Delivered,
    /// A local echo waiting for its acknowledgement.
    Pending,
    /// A local echo that failed.
    Failed(FailReason),
}

/// Who a message row names as its author.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Byline {
    /// A member: `author` is the real author.
    Member,
    /// A webhook post: `author_name` is the webhook's name, shown with a bot
    /// mark; it has no profile and cannot be mentioned or messaged.
    Webhook {
        /// Attachment id of its picture.
        avatar_id: Option<Arc<str>>,
    },
    /// An imported message: `author_name` is the name in the export, and
    /// `author` is the hidden account that owns it.
    Imported {
        /// Role colour as `0xRRGGBB`.
        color: Option<u32>,
    },
}

/// One message in a window. Content-bearing: `Debug` prints ids and sizes.
#[derive(Clone, PartialEq, Eq)]
pub struct MessageRow {
    /// Row key.
    pub key: MessageKey,
    /// The channel or DM.
    pub channel: ChannelId,
    /// Author id.
    pub author: UserId,
    /// The name to show: the webhook or imported name, else the display
    /// name or handle.
    pub author_name: Arc<str>,
    /// Whose name `author_name` is.
    pub byline: Byline,
    /// The author's picture as the server sent it with the message, for one
    /// who is no member any more; a member's is in [`MemberRow::avatar`].
    pub author_avatar: Option<Arc<str>>,
    /// A server-written row's kind; `None` for an ordinary message.
    pub kind: Option<MessageKind>,
    /// Markup text, unparsed.
    pub content: Arc<str>,
    /// `content` parsed once, off the UI thread (section 8): always built
    /// with [`rich_of`] from `content`, so the two never disagree.
    pub rich: Arc<RichText>,
    /// When sent (RFC 3339 text as the server sent it; empty for an echo
    /// that has none yet).
    pub timestamp: Arc<str>,
    /// When last edited.
    pub edited_at: Option<Arc<str>>,
    /// The attachments, in server order.
    pub attachments: Arc<[Attachment]>,
    /// The link cards the server built for this message.
    pub link_cards: LinkCards,
    /// The retry-safe id, when this row was sent by this client.
    pub client_message_id: Option<ClientMessageId>,
    /// The mentions the server honoured: only those are drawn as pings.
    pub mentions: Mentions,
    /// The message this one replies to, with what is known of it.
    pub reply: Option<Arc<ReplyRef>>,
    /// Reaction totals, in the server's order (a new emoji goes last).
    pub reactions: Arc<[Reaction]>,
    /// Pinned in its channel.
    pub pinned: bool,
    /// The thread started on it (the starter message only).
    pub thread: Option<ChannelId>,
    /// What a group DM row records (who was added, the new name, ...);
    /// `Some` only on the `group_*` kinds. Data, not text: the views word it.
    pub group_event: Option<GroupEvent>,
    /// `Some` only on the `call` kind: a DM call log row.
    pub call: Option<Arc<CallLog>>,
    /// The sticker of a sticker message; `content` is then only a fallback.
    pub sticker: Option<MessageSticker>,
    /// The poll of a poll message; `content` is then only a fallback.
    pub poll: Option<Arc<PollRow>>,
    /// Where a forwarded message comes from.
    pub forward: Option<Arc<MessageForward>>,
    /// Delivery state.
    pub state: RowState,
}

/// Most attachments kept on a row; the client itself sends at most 10.
pub const MAX_ROW_ATTACHMENTS: usize = 64;

/// Most different reactions kept on a row.
pub const MAX_ROW_REACTIONS: usize = 128;

/// Most users, and most roles, a row's mentions keep: more than a message
/// of the server's length can name.
pub const MAX_ROW_MENTIONS: usize = 2_048;

/// The name to show for an author, and whose it is.
pub(super) fn shown_author<'a>(
    webhook: Option<&'a WebhookAuthor>,
    imported: Option<&'a ImportedAuthor>,
    member: &'a str,
) -> (&'a str, Byline) {
    if let Some(w) = webhook {
        let avatar_id = w.avatar_id.as_deref().map(Arc::from);
        (w.name.as_str(), Byline::Webhook { avatar_id })
    } else if let Some(i) = imported {
        (i.name.as_str(), Byline::Imported { color: i.color })
    } else {
        (member, Byline::Member)
    }
}

/// The picture of an author who is a real account.
pub(super) fn member_avatar(byline: &Byline, avatar: Option<&str>) -> Option<Arc<str>> {
    avatar
        .filter(|a| *byline == Byline::Member && !a.is_empty())
        .map(Arc::from)
}

/// One emoji's total on a message.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Reaction {
    /// A Unicode emoji or a custom `:shortcode:` (drawn as text when no
    /// custom emoji has that name).
    pub emoji: Arc<str>,
    /// Users who reacted with it; never 0 in a row.
    pub count: u32,
    /// The viewer is one of them.
    pub me: bool,
}

/// The mentions the server honoured for a message: `@everyone` and `@here`
/// only when its sender held the permission, and the users and roles it
/// resolved and notified. An echo honours none until the server answers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Mentions {
    /// `@everyone`.
    pub everyone: bool,
    /// `@here`.
    pub here: bool,
    /// Users the message mentions.
    pub users: Arc<[UserId]>,
    /// Roles the message mentions.
    pub roles: Arc<[RoleId]>,
}

impl MessageRow {
    /// [`Self::from_wire`] with the times that are held against this device's
    /// clock moved onto it; `clock_offset_ms` is the server's minus ours.
    pub fn on_our_clock(m: &ChatMessage, clock_offset_ms: i64) -> Self {
        let mut row = Self::from_wire(m);
        if let Some(poll) = &mut row.poll {
            let poll = Arc::make_mut(poll);
            poll.expires_at_ms = (poll.expires_at_ms).map(|at| at.saturating_sub(clock_offset_ms));
        }
        row
    }

    /// A delivered row from a `chat_message` or a history entry.
    pub fn from_wire(m: &ChatMessage) -> Self {
        let member = m
            .user
            .display_name
            .as_deref()
            .filter(|n| !n.is_empty())
            .unwrap_or(&m.user.username);
        let (name, byline) = shown_author(
            m.webhook_author.as_ref(),
            m.imported_author.as_ref(),
            member,
        );
        Self {
            key: MessageKey::Server(m.id),
            channel: m.channel_id,
            author: m.user.id,
            author_name: clean_name(name),
            author_avatar: member_avatar(&byline, m.user.avatar.as_deref()),
            byline,
            kind: m.kind,
            content: Arc::from(m.content.as_str()),
            rich: rich_of(&m.content),
            timestamp: Arc::from(m.timestamp.0.as_str()),
            edited_at: m.edited_at.as_ref().map(|t| Arc::from(t.0.as_str())),
            attachments: capped(&m.attachments, MAX_ROW_ATTACHMENTS),
            link_cards: LinkCards {
                version: Arc::from(m.edited_at.as_ref().unwrap_or(&m.timestamp).0.as_str()),
                cards: m.link_previews.as_slice().into(),
            },
            client_message_id: m.client_message_id,
            mentions: Mentions {
                everyone: m.mentions_everyone,
                here: m.mentions_here,
                users: capped(&m.mentions, MAX_ROW_MENTIONS),
                roles: capped(&m.mention_roles, MAX_ROW_MENTIONS),
            },
            reply: ReplyRef::from_wire(m),
            reactions: m
                .reactions
                .iter()
                .filter(|r| r.count > 0)
                .take(MAX_ROW_REACTIONS)
                .map(|r| Reaction {
                    emoji: Arc::from(r.emoji.as_str()),
                    count: r.count,
                    me: r.me,
                })
                .collect(),
            pinned: m.pinned,
            thread: m.thread.as_ref().map(|t| t.id),
            group_event: m.group_event.clone(),
            call: m.call.clone().map(Arc::new),
            sticker: m.sticker.clone(),
            poll: m.poll.as_ref().map(|p| Arc::new(PollRow::from_wire(p))),
            forward: m.forward.clone().map(Arc::new),
            state: RowState::Delivered,
        }
    }

    /// A row the server wrote itself (call log, pin, join): read-only.
    pub fn is_server_row(&self) -> bool {
        self.kind.is_some()
    }

    /// Sets new markup text and its parse.
    pub fn set_content(&mut self, content: &str) {
        self.content = Arc::from(content);
        self.rich = rich_of(content);
    }

    /// The parent `id` was deleted: a snippet of it is redacted. `false`
    /// when this row does not reply to it.
    pub fn redact_reply(&mut self, id: MessageId) -> bool {
        match &self.reply {
            Some(r) if r.id == id && r.snippet != Some(ReplySnippet::Deleted) => {
                self.reply = Some(Arc::new(ReplyRef {
                    id,
                    snippet: Some(ReplySnippet::Deleted),
                }));
                true
            }
            _ => false,
        }
    }

    /// The parent `id` was edited to `content`: a live snippet of it shows
    /// the new text, cut like the server's. `false` when
    /// nothing changed.
    pub fn refresh_reply(&mut self, id: MessageId, content: &str) -> bool {
        let Some(r) = &self.reply else {
            return false;
        };
        let Some(ReplySnippet::Live {
            author,
            author_name,
            byline,
            avatar,
            text,
            has_attachments,
        }) = &r.snippet
        else {
            return false;
        };
        if r.id != id {
            return false;
        }
        let new = reply_text(content);
        if *text == new {
            return false;
        }
        self.reply = Some(Arc::new(ReplyRef {
            id,
            snippet: Some(ReplySnippet::Live {
                author: *author,
                author_name: Arc::clone(author_name),
                byline: byline.clone(),
                avatar: avatar.clone(),
                text: new,
                has_attachments: *has_attachments,
            }),
        }));
        true
    }

    /// Applies one user's reaction change. The viewer's own change is
    /// idempotent through `me` (an echo of an optimistic change, or the
    /// same change from another device, applies once); another user's is a
    /// count change. `false` when nothing changed.
    pub fn apply_reaction(&mut self, emoji: &str, action: ReactionAction, mine: bool) -> bool {
        let mut list = self.reactions.to_vec();
        let full = list.len() >= MAX_ROW_REACTIONS;
        match (action, list.iter_mut().find(|r| &*r.emoji == emoji)) {
            (ReactionAction::Add, Some(held)) => {
                if mine && held.me {
                    return false;
                }
                held.count = held.count.saturating_add(1);
                held.me |= mine;
            }
            (ReactionAction::Add, None) if full => return false,
            (ReactionAction::Add, None) => list.push(Reaction {
                emoji: Arc::from(emoji),
                count: 1,
                me: mine,
            }),
            (ReactionAction::Remove, Some(held)) => {
                if mine && !held.me {
                    return false;
                }
                // The viewer's own reaction is counted: another user's
                // removal never takes the last count while `me` holds it.
                if !mine && held.me && held.count <= 1 {
                    return false;
                }
                held.count = held.count.saturating_sub(1);
                if mine {
                    held.me = false;
                }
                if held.count == 0 {
                    list.retain(|r| &*r.emoji != emoji);
                }
            }
            (ReactionAction::Remove, None) => return false,
        }
        self.reactions = list.into();
        true
    }

    /// The server id, for a delivered row.
    pub fn server_id(&self) -> Option<MessageId> {
        match self.key {
            MessageKey::Server(id) => Some(id),
            MessageKey::Local(_) => None,
        }
    }
}

impl fmt::Debug for MessageRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageRow")
            .field("key", &self.key)
            .field("channel", &self.channel)
            .field("author", &self.author)
            .field("byline", &self.byline)
            .field("kind", &self.kind)
            .field("content_len", &self.content.len())
            .field("attachments", &self.attachments.len())
            .field("link_cards", &self.link_cards.cards.len())
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::tests::row;
    use owncord_proto::ChatMessageKind;
    use owncord_proto::payloads::ChatMessage;
    use owncord_text::{RunKind, Style};

    fn wire(content: &str, everyone: bool) -> ChatMessage {
        serde_json::from_value(serde_json::json!({
            "id": 7, "channel_id": 1,
            "user": {"id": 2, "username": "u2"},
            "content": content, "timestamp": "2026-12-16T00:00:00Z",
            "mentions_everyone": everyone
        }))
        .unwrap()
    }

    /// A row's markup is parsed, and an edit parses the new text; the
    /// broadcast flags come from the server and survive the edit.
    #[test]
    fn rows_carry_parsed_markup_and_the_broadcast_flags() {
        warm_markup();
        let mut row = MessageRow::from_wire(&wire("**hi** @everyone", true));
        assert!(row.rich.runs()[0].style.contains(Style::STRONG));
        assert!(row.rich.runs().iter().any(|r| r.kind == RunKind::Everyone));
        assert_eq!((row.mentions.everyone, row.mentions.here), (true, false));
        row.set_content("plain now");
        assert_eq!(row.rich.text(), "plain now");
        assert!(row.mentions.everyone);
        assert!(!MessageRow::from_wire(&wire("x", false)).mentions.everyone);
    }

    #[test]
    fn byline_names_the_real_author() {
        let plain = row("");
        assert_eq!(
            (&*plain.author_name, &plain.byline),
            ("Hidden", &Byline::Member)
        );

        let hook = row(r#","webhook_author":{"name":"CI","avatar_id":"f"}"#);
        assert_eq!(&*hook.author_name, "CI");
        assert_eq!(
            hook.byline,
            Byline::Webhook {
                avatar_id: Some(Arc::from("f"))
            }
        );

        let old = row(r##","imported_author":{"name":"Old","color":"#ff0000"}"##);
        assert_eq!(&*old.author_name, "Old");
        assert_eq!(
            old.byline,
            Byline::Imported {
                color: Some(0xff_00_00)
            }
        );
    }

    #[test]
    fn a_message_keeps_only_so_many_attachments_and_reactions() {
        let file = r#"{"id":"f","filename":"a","size":1}"#;
        let many = |item: &str, n: usize| vec![item; n].join(",");
        let reactions: Vec<String> = (0..MAX_ROW_REACTIONS + 5)
            .map(|i| format!(r#"{{"emoji":"e{i}","count":1,"me":false}}"#))
            .collect();
        let mut full = row(&format!(
            r#","attachments":[{}],"reactions":[{}],"mentions":[{}]"#,
            many(file, MAX_ROW_ATTACHMENTS + 5),
            reactions.join(","),
            many("3", MAX_ROW_MENTIONS + 5),
        ));
        assert_eq!(full.attachments.len(), MAX_ROW_ATTACHMENTS);
        assert_eq!(full.reactions.len(), MAX_ROW_REACTIONS);
        assert_eq!(full.mentions.users.len(), MAX_ROW_MENTIONS);
        assert!(!full.apply_reaction("new", ReactionAction::Add, false));
        assert!(full.apply_reaction("e0", ReactionAction::Add, false));
        assert_eq!(full.reactions.len(), MAX_ROW_REACTIONS);
    }

    /// The name of a sticker is no markup; other words in that form are.
    #[test]
    fn a_quote_keeps_the_name_of_a_sticker() {
        let reads = |text: &str| reply_text(text).text().to_owned();
        for text in ["[Sticker: _wave_]", "[Sticker: a __b__ -c-]"] {
            assert_eq!(reads(text), text);
        }
        assert_eq!(reads("[Sticker: *wave*]"), "[Sticker: wave]");
        assert_eq!(reads("hi [Sticker: _wave_]"), "hi [Sticker: wave]");
        let long = format!("[Sticker: _{}_]", "a".repeat(30));
        assert_eq!(reads(&long), long.replace('_', ""));
    }

    /// A reply quotes the start of its original, cut where the server cuts
    /// it: a spoiler that the cut opens stays hidden, whoever cut it.
    #[test]
    fn a_quote_hides_the_spoiler_it_cuts() {
        let shown = |row: &MessageRow| match &row.reply.as_ref().unwrap().snippet {
            Some(ReplySnippet::Live { text, .. }) => text.one_line("(-)", |_| None),
            _ => panic!("the parent is live"),
        };
        let long = format!("so ||{}||", "a".repeat(150));
        let cut: String = long.chars().take(REPLY_SNIPPET_CHARS).collect();
        let quotes = |content: &str| {
            row(&format!(
                r#","reply_to":3,"referenced_message":{{"id":3,"content":"{content}"}}"#
            ))
        };
        let mut reply = quotes(&cut);
        assert_eq!(shown(&reply), "so (-)");
        // What the writer left open shows as typed in a short message.
        assert_eq!(shown(&quotes("a || b")), "a || b");
        // An edit of the original, and an original that is loaded.
        let id = MessageId::new(3).unwrap();
        assert!(!reply.refresh_reply(id, &long), "it reads the same");
        assert!(reply.refresh_reply(id, "now ||b||"));
        assert_eq!(shown(&reply), "now (-)");
        assert!(reply.refresh_reply(id, &long));
        assert_eq!(shown(&reply), "so (-)");
        let mut parent = row("");
        parent.set_content(&long);
        reply.reply = Some(ReplyRef::to(id, Some(&parent)));
        assert_eq!(shown(&reply), "so (-)");
    }

    #[test]
    fn any_kind_is_a_server_row() {
        assert!(!row("").is_server_row());
        let pin = row(r#","kind":"pin_add""#);
        assert_eq!(pin.kind, Some(MessageKind::Known(ChatMessageKind::PinAdd)));
        assert!(pin.is_server_row());
        assert!(row(r#","kind":"from_a_newer_server""#).is_server_row());
    }

    #[test]
    fn history_rows_carry_attachments_and_cards_for_their_version() {
        let hash = "a".repeat(64);
        let r = row(&format!(
            r#","edited_at":"2026-11-13 10:15:31",
                "attachments":[{{"id":"u1","filename":"a.png","size":3,"width":2,"height":1}}],
                "link_previews":[{{"url":"https://e.example/","title":"T",
                    "image":{{"hash":"{hash}","width":4,"height":2}}}}]"#
        ));
        assert_eq!(r.attachments.len(), 1);
        assert_eq!(r.attachments[0].width, Some(2));
        assert_eq!(&*r.link_cards.version, "2026-11-13T10:15:31Z");
        assert_eq!(r.link_cards.cards[0].title.as_deref(), Some("T"));
        assert_eq!(&*row("").link_cards.version, "t");
        assert!(row("").link_cards.cards.is_empty());
    }
}
