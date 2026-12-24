//! Immutable rows shared by the reducer and the view models as `Arc`s
//! (section 4.1, D-10). A delta carries rows, never bare ids, so the UI
//! never reads state newer than the delta (section 4.4).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use owncord_proto::payloads::{
    Attachment, CallLog, ChannelKind, ChatMessage, GroupEvent, ImportedAuthor, LinkPreview,
    MessageForward, MessageKind, MessageSticker, NotificationLevel, ReactionAction, ReadyChannel,
    UploadPolicy, UserStatus, WebhookAuthor, WireCategory, WireEmoji, WireSticker,
};
use owncord_proto::{
    CategoryId, ChannelId, ClientMessageId, MessageId, RoleId, UserId, WsErrorCode,
};
use owncord_text::{PlainTextLimits, RichText, is_blank, sanitize_plain};

use crate::forums::ForumBoard;
use crate::polls::PollRow;

/// What a voice channel is and lets the viewer do in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VoiceRules {
    /// The viewer may mute, deafen and disconnect people here (and move
    /// those they outrank); `None` when the server did not say.
    pub can_moderate: Option<bool>,
    /// The viewer may move people out of here; `None` when the server did
    /// not say.
    pub can_move: Option<bool>,
    /// Most people in it; 0 for no limit.
    pub max_users: u32,
    /// The server's AFK channel.
    pub afk: bool,
    /// Most cameras and shared screens in it; 0 for no limit.
    pub max_video: u32,
    /// It asks for a password.
    pub locked: bool,
    /// Joining it makes a room of one's own.
    pub join_to_create: bool,
    /// It is such a room, gone once it stood empty for a while.
    pub temporary: bool,
    /// Whose room it is.
    pub owner: Option<UserId>,
}

/// A channel in the sidebar tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelRow {
    /// Channel id.
    pub id: ChannelId,
    /// Display name (plain text, sanitised before display).
    pub name: Arc<str>,
    /// Channel type.
    pub kind: ChannelKind,
    /// Category, `None` when uncategorised.
    pub category_id: Option<CategoryId>,
    /// Category name as the channel carries it (servers without category
    /// ids send only this); `None` when empty.
    pub category: Option<Arc<str>>,
    /// Category sort position.
    pub category_position: i64,
    /// Sort position within the category.
    pub position: i64,
    /// Topic.
    pub topic: Option<Arc<str>>,
    /// The viewer may post; `None` when the server did not say.
    pub can_send: Option<bool>,
    /// The viewer may attach files; `None` when the server did not say.
    pub can_attach: Option<bool>,
    /// Slow mode does not hold the viewer; `None` when the server did not
    /// say.
    pub can_bypass_slow_mode: Option<bool>,
    /// The least seconds between two messages of one member (slow mode);
    /// `0` is off.
    pub slow_mode: u32,
    /// A voice channel's own text chat choice; `None` follows the server's
    /// switch ([`ServerPolicies::voice_text_chat`]).
    pub text_chat: Option<bool>,
    /// The viewer may delete other members' messages; `None` when the
    /// server did not say (DMs, older servers).
    pub can_delete_others: Option<bool>,
    /// The viewer may pin; `None` when the server did not say.
    pub can_pin: Option<bool>,
    /// The viewer may react; `None` when the server did not say.
    pub can_react: Option<bool>,
    /// NSFW label.
    pub nsfw: bool,
    /// Lock flag.
    pub private: bool,
    /// The viewer consented to this NSFW-labelled channel.
    pub nsfw_acknowledged: bool,
    /// The admin's default notification level for the channel.
    pub notification_default: NotificationLevel,
    /// A voice channel's own part; the default on any other type.
    pub voice: VoiceRules,
    /// A forum's tags and rules; `None` on any other type.
    pub forum: Option<Arc<ForumBoard>>,
}

impl ChannelRow {
    /// Builds a row from the wire object.
    pub fn from_wire(c: &ReadyChannel) -> Self {
        Self {
            id: c.id,
            name: clean_name(&c.name),
            kind: c.kind,
            category_id: c.category_id,
            category: c
                .category
                .as_deref()
                .map(clean_name)
                .filter(|n| !n.is_empty()),
            category_position: c.category_position,
            position: c.position,
            topic: c
                .topic
                .as_deref()
                .map(|t| Arc::from(&*sanitize_plain(t, TOPIC_LIMITS))),
            can_send: c.can_send,
            can_attach: c.can_attach,
            can_bypass_slow_mode: c.can_bypass_slow_mode,
            slow_mode: c.slow_mode,
            text_chat: match c.text_chat.as_deref() {
                Some("on") => Some(true),
                Some("off") => Some(false),
                _ => None,
            },
            can_delete_others: c.can_delete_others,
            can_pin: c.can_pin,
            can_react: c.can_react,
            nsfw: c.nsfw,
            private: c.private,
            nsfw_acknowledged: c.nsfw_acknowledged,
            notification_default: c.default_notification_level.unwrap_or_default(),
            voice: VoiceRules {
                can_moderate: c.can_moderate_voice,
                can_move: c.can_move_voice,
                max_users: c.voice_max_users,
                afk: c.afk,
                max_video: c.voice_max_video,
                locked: c.password_protected,
                join_to_create: c.join_to_create,
                temporary: c.temp_room,
                owner: c.temp_owner_id,
            },
            forum: (c.forum.as_ref()).map(|f| Arc::new(ForumBoard::from_wire(f))),
        }
    }

    /// Applies a `channel_update`: the frame is the whole channel, except
    /// per-viewer verdicts, which it never carries (an absent verdict keeps
    /// the earlier value, protocol.md "channel_update").
    #[must_use]
    pub fn updated_by(&self, c: &ReadyChannel) -> Self {
        let mut next = Self::from_wire(c);
        next.can_send = next.can_send.or(self.can_send);
        next.can_attach = next.can_attach.or(self.can_attach);
        next.can_bypass_slow_mode = next.can_bypass_slow_mode.or(self.can_bypass_slow_mode);
        next.can_delete_others = next.can_delete_others.or(self.can_delete_others);
        next.can_pin = next.can_pin.or(self.can_pin);
        next.can_react = next.can_react.or(self.can_react);
        next.voice.can_moderate = next.voice.can_moderate.or(self.voice.can_moderate);
        next.voice.can_move = next.voice.can_move.or(self.voice.can_move);
        // Per viewer: only `ready` and `nsfw_ack` carry it. The server drops
        // it with the label, so a label put back asks again.
        next.nsfw_acknowledged = self.nsfw_acknowledged && next.nsfw;
        next
    }

    /// The channel is age-restricted and the viewer has not agreed to view
    /// it: none of its content is asked for or shown.
    #[must_use]
    pub fn needs_age_consent(&self) -> bool {
        self.nsfw && !self.nsfw_acknowledged
    }

    /// How long slow mode holds the viewer back after a message, if it
    /// does. A server that does not say whether the viewer is exempt is
    /// left to judge itself.
    pub fn slow_mode(&self) -> Option<Duration> {
        (self.slow_mode > 0 && self.can_bypass_slow_mode == Some(false))
            .then(|| Duration::from_secs(self.slow_mode.into()))
    }
}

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

/// The server cuts a reply snippet to this many characters.
pub const REPLY_SNIPPET_CHARS: usize = 100;

/// Most attachments kept on a row; the client itself sends at most 10.
pub const MAX_ROW_ATTACHMENTS: usize = 64;
/// Most different reactions kept on a row.
pub const MAX_ROW_REACTIONS: usize = 128;
/// Most users, and most roles, a row's mentions keep: more than a message
/// of the server's length can name.
pub const MAX_ROW_MENTIONS: usize = 2_048;

/// A channel topic: one line, as long as the server lets it be.
const TOPIC_LIMITS: PlainTextLimits = PlainTextLimits {
    max_chars: 1_024,
    ..PlainTextLimits::NAME
};

/// A welcome message: with its line breaks, as long as the server lets it be.
const WELCOME_LIMITS: PlainTextLimits = PlainTextLimits {
    max_chars: 500,
    ..PlainTextLimits::TEXT
};

/// The text a new server has; it says nothing.
const DEFAULT_WELCOME: &str = "Welcome!";

/// The server's welcome message (`motd`); `None` when the server's owner
/// wrote none.
pub(crate) fn welcome(motd: Option<&str>) -> Option<Arc<str>> {
    let text = sanitize_plain(motd?.trim(), WELCOME_LIMITS);
    let said = !is_blank(&text) && text != DEFAULT_WELCOME;
    said.then(|| Arc::from(&*text))
}

/// A name from the server as it may be drawn: one line, capped, without
/// direction overrides or stacked marks (NET-6, REN-6).
pub(crate) fn clean_name(s: &str) -> Arc<str> {
    Arc::from(&*sanitize_plain(s, PlainTextLimits::NAME))
}

/// The first `most` of a list from the server.
pub(crate) fn capped<T: Clone>(list: &[T], most: usize) -> Arc<[T]> {
    list[..list.len().min(most)].into()
}

/// The replied-to message of a reply. The server's snippet when it sent
/// one; otherwise only the id, and the view looks the parent up in the
/// loaded rows (then "unknown message").
#[derive(Clone, PartialEq, Eq)]
pub struct ReplyRef {
    /// The parent.
    pub id: MessageId,
    /// The server's snippet, `None` when it sent none (a replayed frame,
    /// an older server).
    pub snippet: Option<ReplySnippet>,
}

/// What the server said about a replied-to message.
#[derive(Clone, PartialEq, Eq)]
pub enum ReplySnippet {
    /// The parent was deleted (redacted: no author, no text).
    Deleted,
    /// The parent as it was when this message was read.
    Live {
        /// Its author; `None` for an imported parent.
        author: Option<UserId>,
        /// The name to show: the imported name, else the handle (the view
        /// prefers the member's current display name when it knows them).
        author_name: Arc<str>,
        /// Whose name that is.
        byline: Byline,
        /// The author's picture, as in [`MessageRow::author_avatar`].
        avatar: Option<Arc<str>>,
        /// The start of its text: the first [`REPLY_SNIPPET_CHARS`]
        /// characters, parsed.
        text: Arc<RichText>,
        /// It has attachments (shown when the text is empty).
        has_attachments: bool,
    },
}

impl fmt::Debug for ReplySnippet {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Deleted => f.write_str("Deleted"),
            Self::Live {
                author,
                text,
                has_attachments,
                ..
            } => f
                .debug_struct("Live")
                .field("author", author)
                .field("text_len", &text.text().len())
                .field("has_attachments", has_attachments)
                .finish_non_exhaustive(),
        }
    }
}

impl fmt::Debug for ReplyRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let snippet = match &self.snippet {
            None => "none",
            Some(ReplySnippet::Deleted) => "deleted",
            Some(ReplySnippet::Live { .. }) => "live",
        };
        f.debug_struct("ReplyRef")
            .field("id", &self.id)
            .field("snippet", &snippet)
            .finish()
    }
}

/// The name to show for an author, and whose it is.
fn shown_author<'a>(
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
fn member_avatar(byline: &Byline, avatar: Option<&str>) -> Option<Arc<str>> {
    avatar
        .filter(|a| *byline == Byline::Member && !a.is_empty())
        .map(Arc::from)
}

impl ReplyRef {
    /// A reference to `id`, with a snippet of `parent` when it is loaded.
    pub(crate) fn to(id: MessageId, parent: Option<&MessageRow>) -> Arc<Self> {
        Arc::new(Self {
            id,
            snippet: parent.map(|p| ReplySnippet::Live {
                author: (p.byline == Byline::Member).then_some(p.author),
                author_name: Arc::clone(&p.author_name),
                byline: p.byline.clone(),
                avatar: p.author_avatar.clone(),
                text: reply_text(&p.content),
                has_attachments: !p.attachments.is_empty(),
            }),
        })
    }

    fn from_wire(m: &ChatMessage) -> Option<Arc<Self>> {
        let id = m
            .reply_to
            .or_else(|| m.referenced_message.as_ref().map(|r| r.id))?;
        let snippet = m
            .referenced_message
            .as_ref()
            .filter(|r| r.id == id)
            .map(|r| {
                if r.deleted {
                    return ReplySnippet::Deleted;
                }
                let member = r.user.as_ref();
                let (name, byline) = shown_author(
                    r.webhook_author.as_ref(),
                    r.imported_author.as_ref(),
                    member.map_or("", |u| u.username.as_str()),
                );
                ReplySnippet::Live {
                    author: member.filter(|_| byline == Byline::Member).map(|u| u.id),
                    author_name: clean_name(name),
                    avatar: member_avatar(&byline, member.and_then(|u| u.avatar.as_deref())),
                    byline,
                    text: reply_text(&r.content),
                    has_attachments: r.has_attachments,
                }
            });
        Some(Arc::new(Self { id, snippet }))
    }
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

/// A message's link cards and the message version they stand for
/// (protocol.md "message_link_previews"). A history row carries the
/// message's own version, so a frame built for an older text is dropped even
/// when the row has no cards.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkCards {
    /// The `content_version` (`edited_at`, else `timestamp`); empty for an
    /// echo. Plain string order is time order.
    pub version: Arc<str>,
    /// The cards, at most five.
    pub cards: Arc<[LinkPreview]>,
}

impl LinkCards {
    /// Takes `cards` built for `version` unless the cards held stand for a
    /// newer version; an equal version replaces (two edits in one second
    /// share it, and the later frame is the newer state).
    pub fn offer(&mut self, version: &str, cards: &[LinkPreview]) -> CardOffer {
        if version < &*self.version {
            return CardOffer::Refused;
        }
        let changed = *self.cards != *cards;
        let newer = &*self.version != version;
        if newer {
            self.version = Arc::from(version);
        }
        if changed {
            self.cards = cards.into();
            CardOffer::Changed
        } else if newer {
            CardOffer::VersionOnly
        } else {
            CardOffer::Same
        }
    }
}

/// What [`LinkCards::offer`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardOffer {
    /// The cards held stand for a newer version: nothing changed.
    Refused,
    /// Same version and cards: nothing changed.
    Same,
    /// Only the version moved on: keep the row, the cards drawn stay.
    VersionOnly,
    /// The cards changed: keep the row and redraw it.
    Changed,
}

impl CardOffer {
    /// Whether the row changed and must be stored.
    pub fn stored(self) -> bool {
        matches!(self, Self::VersionOnly | Self::Changed)
    }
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
        let at = self.reactions.iter().position(|r| &*r.emoji == emoji);
        let mut list = self.reactions.to_vec();
        match (action, at) {
            (ReactionAction::Add, Some(i)) => {
                if mine && list[i].me {
                    return false;
                }
                list[i].count = list[i].count.saturating_add(1);
                list[i].me |= mine;
            }
            (ReactionAction::Add, None) if list.len() >= MAX_ROW_REACTIONS => return false,
            (ReactionAction::Add, None) => list.push(Reaction {
                emoji: Arc::from(emoji),
                count: 1,
                me: mine,
            }),
            (ReactionAction::Remove, Some(i)) => {
                if mine && !list[i].me {
                    return false;
                }
                // The viewer's own reaction is counted: another user's
                // removal never takes the last count while `me` holds it.
                if !mine && list[i].me && list[i].count <= 1 {
                    return false;
                }
                list[i].count = list[i].count.saturating_sub(1);
                if mine {
                    list[i].me = false;
                }
                if list[i].count == 0 {
                    list.remove(i);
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

/// A server member's profile and roles (protocol.md "ready" `members[]`,
/// `member_join`, `member_update`, `user_update`). Presence is a separate
/// row ([`PresenceRow`]) so a status flip does not touch the profile.
/// Content-bearing (`about`): `Debug` prints ids and sizes.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemberRow {
    /// User id.
    pub id: UserId,
    /// The name to render: the display name when set and not blank,
    /// otherwise the username. Derived: change it only through
    /// [`MemberRow::with_username`] and [`MemberRow::with_display_name`].
    pub name: Arc<str>,
    /// The unique handle; mentions resolve against it.
    pub username: Arc<str>,
    /// Nickname, `None` when unset.
    pub display_name: Option<Arc<str>>,
    /// Avatar file path, `None` when unset.
    pub avatar: Option<Arc<str>>,
    /// Every role held, top role first; the tail in server order (sort it
    /// by role position when needed, protocol.md "member_update").
    pub role_ids: Arc<[RoleId]>,
    /// Lower-case name of the top role, as the server sends it.
    pub top_role: Arc<str>,
    /// About Me text, `None` when unset.
    pub about: Option<Arc<str>>,
    /// Profile banner file path, `None` when unset.
    pub banner: Option<Arc<str>>,
    /// Banner colour (`#rgb` or `#rrggbb`), `None` when unset.
    pub banner_color: Option<Arc<str>>,
    /// Account creation time (RFC 3339), `None` from an older server.
    pub created_at: Option<Arc<str>>,
    /// Long-term voice E2EE identity key (base64), `None` when unpublished.
    pub identity_public_key: Option<Arc<str>>,
}

impl MemberRow {
    /// A member with only a handle: no nickname, roles or profile.
    pub fn new(id: UserId, username: &str) -> Self {
        let username = clean_name(username);
        Self {
            id,
            name: Arc::clone(&username),
            username,
            display_name: None,
            avatar: None,
            role_ids: Arc::from([]),
            top_role: Arc::from(""),
            about: None,
            banner: None,
            banner_color: None,
            created_at: None,
            identity_public_key: None,
        }
    }

    /// Sets the nickname and recomputes [`MemberRow::name`].
    #[must_use]
    pub fn with_display_name(mut self, display_name: Option<&str>) -> Self {
        self.display_name = display_name.map(clean_name);
        self.rename();
        self
    }

    /// Sets the handle and recomputes [`MemberRow::name`].
    #[must_use]
    pub fn with_username(mut self, username: &str) -> Self {
        self.username = clean_name(username);
        self.rename();
        self
    }

    fn rename(&mut self) {
        self.name = match self.display_name.as_ref().filter(|n| !is_blank(n)) {
            Some(n) => Arc::clone(n),
            None => Arc::clone(&self.username),
        };
    }
}

impl fmt::Debug for MemberRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemberRow")
            .field("id", &self.id)
            .field("name_len", &self.name.len())
            .field("roles", &self.role_ids.len())
            .field("about_len", &self.about.as_ref().map_or(0, |a| a.len()))
            .finish_non_exhaustive()
    }
}

/// The game a member is playing (`activity`). Content-bearing: `Debug`
/// prints sizes.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GameActivity {
    /// Game name, never blank.
    pub name: Arc<str>,
    /// When it started, Unix ms.
    pub started_at_ms: i64,
}

/// The song a member is listening to (`listening`). Content-bearing:
/// `Debug` prints sizes.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListeningActivity {
    /// Title, never blank.
    pub title: Arc<str>,
    /// Artist, may be empty.
    pub artist: Arc<str>,
    /// Player app, never blank.
    pub player: Arc<str>,
    /// When the song would have started, Unix ms.
    pub started_at_ms: i64,
    /// Length in ms; 0 when unknown.
    pub duration_ms: u64,
}

impl GameActivity {
    /// A game; `None` for a blank name (no game).
    pub fn new(name: &str, started_at_ms: i64) -> Option<Self> {
        let name = clean_name(name);
        (!is_blank(&name)).then_some(Self {
            name,
            started_at_ms,
        })
    }
}

impl fmt::Debug for GameActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GameActivity")
            .field("name_len", &self.name.len())
            .field("started_at_ms", &self.started_at_ms)
            .finish()
    }
}

impl ListeningActivity {
    /// A song; `None` when the title or player is blank (no song).
    pub fn new(
        title: &str,
        artist: &str,
        player: &str,
        started_at_ms: i64,
        duration_ms: u64,
    ) -> Option<Self> {
        let (title, player) = (clean_name(title), clean_name(player));
        (!is_blank(&title) && !is_blank(&player)).then(|| Self {
            title,
            artist: clean_name(artist),
            player,
            started_at_ms,
            duration_ms,
        })
    }
}

impl fmt::Debug for ListeningActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListeningActivity")
            .field("title_len", &self.title.len())
            .field("started_at_ms", &self.started_at_ms)
            .field("duration_ms", &self.duration_ms)
            .finish_non_exhaustive()
    }
}

/// A member's presence as this viewer sees it (protocol.md "presence").
/// Content-bearing (`custom_status`): `Debug` prints sizes.
#[derive(Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct PresenceRow {
    /// Status; per viewer.
    pub status: UserStatus,
    /// Custom status line, `None` when unset.
    pub custom_status: Option<Arc<str>>,
    /// Shown as on the phone app.
    pub mobile: bool,
    /// Game, `None` when none.
    pub activity: Option<GameActivity>,
    /// Song, `None` when none.
    pub listening: Option<ListeningActivity>,
    /// The viewer's own row only: when their status goes back to Online,
    /// Unix ms.
    pub until_ms: Option<i64>,
    /// The viewer's own row only: when the custom status clears, Unix ms.
    pub custom_until_ms: Option<i64>,
}

impl PresenceRow {
    /// A presence with only a status.
    pub fn new(status: UserStatus) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }
}

impl fmt::Debug for PresenceRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PresenceRow")
            .field("status", &self.status)
            .field(
                "custom_status_len",
                &self.custom_status.as_ref().map_or(0, |s| s.len()),
            )
            .field("mobile", &self.mobile)
            .field("activity", &self.activity.is_some())
            .field("listening", &self.listening.is_some())
            .finish()
    }
}

/// A server role (protocol.md "ready" `roles[]`, `roles_update`).
/// `Debug` prints the name's size only.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RoleRow {
    /// Role id.
    pub id: RoleId,
    /// Name.
    pub name: Arc<str>,
    /// Colour (`#rrggbb`), `None` when unset.
    pub color: Option<Arc<str>>,
    /// Permission bits.
    pub permissions: u64,
    /// Sort position; higher ranks first.
    pub position: i64,
    /// The default role every member holds.
    pub is_default: bool,
    /// Its own member-list group. A role from an older server that omits
    /// the flag is hoisted (the reducer reads absent as `true`).
    pub hoist: bool,
    /// Any member may mention it.
    pub mentionable: bool,
}

impl RoleRow {
    /// A role with a name and position and every flag off.
    pub fn new(id: RoleId, name: &str, position: i64) -> Self {
        Self {
            id,
            name: clean_name(name),
            color: None,
            permissions: 0,
            position,
            is_default: false,
            hoist: false,
            mentionable: false,
        }
    }
}

impl fmt::Debug for RoleRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoleRow")
            .field("id", &self.id)
            .field("name_len", &self.name.len())
            .field("position", &self.position)
            .finish_non_exhaustive()
    }
}

/// One active member timeout this viewer may see (`member_timeouts`). The
/// reducer parses the time once and drops entries it cannot read; a
/// consumer treats an entry as ended once now passes `expires_at_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemberTimeout {
    /// The member.
    pub user: UserId,
    /// When it ends, Unix ms on this device's clock.
    pub expires_at_ms: i64,
}

impl MemberTimeout {
    /// A timeout of `user` ending at `expires_at_ms`.
    pub const fn new(user: UserId, expires_at_ms: i64) -> Self {
        Self {
            user,
            expires_at_ms,
        }
    }

    /// Whether it is still in force at `now_ms`.
    pub const fn active_at(&self, now_ms: i64) -> bool {
        now_ms < self.expires_at_ms
    }
}

/// A DM participant other than the viewer, as the DM summary carries them.
/// The member list's rows are fresher for names and presence; this is the
/// fallback for someone it does not hold.
#[derive(Clone, PartialEq, Eq)]
pub struct DmPeer {
    /// User id.
    pub id: UserId,
    /// Handle.
    pub username: Arc<str>,
    /// Nickname; empty when unset.
    pub display_name: Arc<str>,
    /// Avatar path or URL; empty when none.
    pub avatar: Arc<str>,
    /// Presence as this viewer sees it.
    pub status: UserStatus,
}

impl fmt::Debug for DmPeer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmPeer")
            .field("id", &self.id)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

/// One open DM conversation (protocol.md "Direct Messages"). Its unread
/// counters travel as `UnreadChanged` like a channel's. Content-bearing
/// (the last line, a group's name): `Debug` prints ids and sizes.
#[derive(Clone, PartialEq, Eq)]
pub struct DmRow {
    /// The DM's channel id.
    pub id: ChannelId,
    /// Group name; empty for a 1:1 DM and an unnamed group.
    pub name: Arc<str>,
    /// A group DM.
    pub is_group: bool,
    /// Everyone but the viewer, in the server's order.
    pub peers: Arc<[DmPeer]>,
    /// A group's owner.
    pub owner: Option<UserId>,
    /// A group's icon file URL; empty when none.
    pub icon: Arc<str>,
    /// The newest message, `None` when empty.
    pub last_message: Option<MessageId>,
    /// Who wrote it, when it arrived while connected: a summary does not say.
    pub last_author: Option<UserId>,
    /// The newest message's text, parsed whole: a cut could open a spoiler
    /// (D-371).
    pub preview: Arc<RichText>,
    /// The newest message's time (RFC 3339); empty when unknown.
    pub last_at: Arc<str>,
}

impl DmRow {
    /// The row of a wire summary.
    pub fn from_wire(s: &owncord_proto::payloads::DmSummary) -> Self {
        let peers: Vec<DmPeer> = s
            .others()
            .into_iter()
            .map(|u| DmPeer {
                id: u.id,
                username: clean_name(&u.username),
                display_name: clean_name(&u.display_name),
                avatar: Arc::from(u.avatar),
                status: u.status,
            })
            .collect();
        Self {
            id: s.channel_id,
            name: clean_name(&s.name),
            is_group: s.is_group,
            peers: peers.into(),
            owner: s.owner_id,
            icon: Arc::from(s.icon.as_str()),
            last_message: s.last_message_id,
            last_author: None,
            preview: rich_of(&s.last_message),
            last_at: Arc::from(s.last_message_at.as_str()),
        }
    }

    /// The row after a newer message: its id, author, text and time.
    #[must_use]
    pub fn with_message(&self, id: MessageId, author: UserId, text: &str, at: &str) -> Self {
        Self {
            last_message: Some(id),
            last_author: Some(author),
            preview: rich_of(text),
            last_at: Arc::from(at),
            ..self.clone()
        }
    }

    /// The row after its newest message was deleted: no text until the
    /// list is read again.
    #[must_use]
    pub fn without_preview(&self) -> Self {
        Self {
            last_author: None,
            last_at: Arc::from(""),
            ..self.with_preview("")
        }
    }

    /// The row after its newest message was edited.
    #[must_use]
    pub fn with_preview(&self, text: &str) -> Self {
        Self {
            preview: rich_of(text),
            ..self.clone()
        }
    }
}

impl fmt::Debug for DmRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmRow")
            .field("id", &self.id)
            .field("is_group", &self.is_group)
            .field("peers", &self.peers.len())
            .field("last_message", &self.last_message)
            .field("preview_len", &self.preview.text().len())
            .finish_non_exhaustive()
    }
}

/// A channel's or DM's unread counters for this viewer (protocol.md
/// "read_state", "mention_count", `ready` `channels[]`). A DM's entry is
/// cleared by the `ChannelRemoved` its reducer emits when the DM closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct UnreadRow {
    /// Unread messages, capped at 100 by the server (show "99+").
    pub unread: u32,
    /// Unread mentions, never capped.
    pub mentions: u32,
    /// The viewer's read pointer, `None` when nothing was read.
    pub last_read: Option<MessageId>,
    /// The newest live message, `None` when empty or unknown.
    pub last_message: Option<MessageId>,
}

/// A channel category (`ready.categories`, `channel_categories`; only
/// channel managers get the list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryRow {
    /// Category id.
    pub id: CategoryId,
    /// Name (plain text, sanitised before display).
    pub name: Arc<str>,
    /// Sort position.
    pub position: i64,
}

impl CategoryRow {
    /// Builds a row from the wire object.
    pub fn from_wire(c: &WireCategory) -> Self {
        Self {
            id: c.id,
            name: clean_name(&c.name),
            position: c.position,
        }
    }
}

/// A custom emoji of the server. Whether it is animated is not on the wire:
/// the image decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmojiRow {
    /// Emoji id.
    pub id: i64,
    /// Lowercase shortcode without colons.
    pub shortcode: Arc<str>,
    /// Server-relative image path (needs the session token).
    pub url: Arc<str>,
}

impl EmojiRow {
    /// Builds a row from the wire object.
    pub fn from_wire(e: &WireEmoji) -> Self {
        Self {
            id: e.id,
            shortcode: clean_name(&e.shortcode),
            url: Arc::from(e.url.as_str()),
        }
    }
}

/// A custom sticker of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickerRow {
    /// Sticker id.
    pub id: i64,
    /// Display name.
    pub name: Arc<str>,
    /// The related emoji or `:shortcode:` the picker searches by.
    pub emoji: Option<Arc<str>>,
    /// Server-relative image path (needs the session token).
    pub url: Arc<str>,
}

impl StickerRow {
    /// Builds a row from the wire object.
    pub fn from_wire(s: &WireSticker) -> Self {
        Self {
            id: s.id,
            name: clean_name(&s.name),
            emoji: s.emoji.as_deref().filter(|e| !e.is_empty()).map(clean_name),
            url: Arc::from(s.url.as_str()),
        }
    }
}

/// The server's policies as the client follows them (`auth_ok`, the policy
/// frames and `server_settings`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServerPolicies {
    /// Upload limits and extension lists.
    pub upload: UploadPolicy,
    /// Member activity (games and music) shown; `None` leaves the answer to
    /// `ready.capabilities`.
    pub game_activity: Option<bool>,
    /// Video upload cap per person in bits per second; `0` = none.
    pub max_video_bitrate: u64,
    /// The admin's default notification level.
    pub notification_default: NotificationLevel,
    /// Voice channel text chat switched on server-wide.
    pub voice_text_chat: bool,
    /// Ask the media server for FlexFEC repair on received video.
    pub video_fec: bool,
    /// The server builds link cards (`ready.capabilities.link_previews`):
    /// a link without a card has none yet, and nothing is fetched from the
    /// linked site.
    pub link_cards: bool,
    /// `ready.capabilities.game_activity`; [`Self::shows_games`] decides.
    pub games_supported: bool,
    /// The server has threads (`ready.capabilities.threads`): only then
    /// may a message start one.
    pub threads: bool,
    /// The server has forums (`ready.capabilities.forums`): only then may
    /// one be made.
    pub forums: bool,
    /// The server keeps sidebar pins (`ready.capabilities.sidebar_pins`):
    /// only then may a channel or DM be pinned.
    pub sidebar_pins: bool,
    /// When the viewer's new-member wait ends, Unix ms on this device's
    /// clock; `None` when there is none.
    pub new_member_wait_until_ms: Option<i64>,
    /// The welcome message the server's owner wrote (`motd`).
    pub welcome: Option<Arc<str>>,
}

impl ServerPolicies {
    /// Whether the server shows what a member plays or listens to: its
    /// switch, or `ready` for a server that states none.
    #[must_use]
    pub fn shows_games(&self) -> bool {
        self.game_activity.unwrap_or(self.games_supported)
    }
}

impl Default for ServerPolicies {
    fn default() -> Self {
        Self {
            upload: UploadPolicy {
                max_upload_bytes: crate::server_state::DEFAULT_MAX_UPLOAD_BYTES,
                blocked_extensions: Vec::new(),
                allowed_extensions: Vec::new(),
                thumbnails: false,
                staged_lifetime_seconds: None,
            },
            game_activity: None,
            max_video_bitrate: 0,
            notification_default: NotificationLevel::Unset,
            voice_text_chat: true,
            video_fec: false,
            link_cards: false,
            threads: false,
            forums: false,
            games_supported: false,
            sidebar_pins: false,
            new_member_wait_until_ms: None,
            welcome: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_proto::ChatMessageKind;
    use owncord_proto::payloads::ChatMessage;
    use owncord_text::{RunKind, Style};

    use super::*;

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

    fn row(extra: &str) -> MessageRow {
        let m: ChatMessage = serde_json::from_str(&format!(
            r#"{{"id":1,"channel_id":1,"user":{{"id":9,"username":"hidden","display_name":"Hidden"}},
                "content":"x","timestamp":"t"{extra}}}"#
        ))
        .unwrap();
        MessageRow::from_wire(&m)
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
    fn a_welcome_message_is_what_the_owner_wrote() {
        let said = |motd: &str| welcome(Some(motd)).map(|t| t.to_string());
        assert_eq!(welcome(None), None);
        for nothing in ["", " \n ", "Welcome!", " Welcome! ", "\u{200b}"] {
            assert_eq!(said(nothing), None, "{nothing:?}");
        }
        assert_eq!(said("One\r\nTwo\u{202e}"), Some("One\nTwo".into()));
        assert_eq!(said(&"a".repeat(900)).unwrap().chars().count(), 500);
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

    #[test]
    fn a_reply_quotes_the_shown_author() {
        let quote = |author: &str| {
            let r = row(&format!(
                r#","reply_to":3,"referenced_message":{{"id":3,"user":{{"id":9,"username":"hidden"}},
                    "content":"hi"{author}}}"#
            ));
            match r.reply.as_ref().unwrap().snippet.clone().unwrap() {
                ReplySnippet::Live {
                    author,
                    author_name,
                    byline,
                    ..
                } => (author, author_name.to_string(), byline),
                ReplySnippet::Deleted => panic!("the parent is live"),
            }
        };
        assert_eq!(
            quote(""),
            (UserId::new(9), "hidden".to_owned(), Byline::Member)
        );
        assert_eq!(
            quote(r#","webhook_author":{"webhook_id":4,"name":"CI"}"#),
            (None, "CI".to_owned(), Byline::Webhook { avatar_id: None })
        );
        assert_eq!(
            quote(r#","imported_author":{"name":"Old"}"#),
            (None, "Old".to_owned(), Byline::Imported { color: None })
        );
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

    /// Older frames lose, equal and newer ones replace, and a row without
    /// cards still drops a frame built for an older text.
    #[test]
    fn link_cards_take_only_frames_at_least_as_new() {
        let card = |t: &str| {
            let r = row(&format!(
                r#","link_previews":[{{"url":"https://e.example/","title":"{t}"}}]"#
            ));
            r.link_cards.cards[0].clone()
        };
        let mut held = LinkCards {
            version: Arc::from("2026-01-01 00:00:02"),
            cards: Arc::from([]),
        };
        assert_eq!(
            held.offer("2026-01-01 00:00:01", &[card("old")]),
            CardOffer::Refused
        );
        assert!(held.cards.is_empty());
        assert_eq!(
            held.offer("2026-01-01 00:00:02", &[card("same")]),
            CardOffer::Changed
        );
        assert_eq!(
            held.offer("2026-01-01 00:00:02", &[card("later frame")]),
            CardOffer::Changed
        );
        assert_eq!(held.cards[0].title.as_deref(), Some("later frame"));
        assert_eq!(
            held.offer("2026-01-01 00:00:02", &[card("later frame")]),
            CardOffer::Same
        );
        assert_eq!(held.offer("2026-01-01 00:00:03", &[]), CardOffer::Changed);
        assert!(held.cards.is_empty());
        assert_eq!(&*held.version, "2026-01-01 00:00:03");
        assert_eq!(
            held.offer("2026-01-01 00:00:04", &[]),
            CardOffer::VersionOnly
        );
        assert_eq!(&*held.version, "2026-01-01 00:00:04");
        assert_eq!(
            held.offer("2026-01-01 00:00:03", &[card("stale")]),
            CardOffer::Refused
        );
        assert!(held.cards.is_empty());
    }
}
