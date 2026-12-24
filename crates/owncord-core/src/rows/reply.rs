//! The quoted parent of a reply.

use super::message::{member_avatar, shown_author};
use super::*;
use owncord_proto::payloads::ChatMessage;
use owncord_proto::{MessageId, UserId};
use std::fmt;
use std::sync::Arc;

/// The server cuts a reply snippet to this many characters.
pub const REPLY_SNIPPET_CHARS: usize = 100;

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
        /// Its text, cut by the server to 100 characters (markup).
        text: Arc<str>,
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
                .field("text_len", &text.len())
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
                text: Arc::from(
                    p.content
                        .chars()
                        .take(REPLY_SNIPPET_CHARS)
                        .collect::<String>(),
                ),
                has_attachments: !p.attachments.is_empty(),
            }),
        })
    }

    pub(super) fn from_wire(m: &ChatMessage) -> Option<Arc<Self>> {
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
                    text: Arc::from(
                        r.content
                            .chars()
                            .take(REPLY_SNIPPET_CHARS)
                            .collect::<String>(),
                    ),
                    has_attachments: r.has_attachments,
                }
            });
        Some(Arc::new(Self { id, snippet }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::tests::row;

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
}
