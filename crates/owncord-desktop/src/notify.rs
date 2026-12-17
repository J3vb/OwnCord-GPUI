//! Notification text, tags and the `Notifier` seam (design note
//! `docs/architecture-notes/platform.md` section 5, REN-8).
//!
//! The client decides *whether* to notify; this module decides *what the
//! notice says*, always as bounded plain text, and names the adapter trait
//! each OS implements in `owncord-platform`.

use std::sync::Arc;

use owncord_proto::ChannelId;
use owncord_text::deep_link::{DeepLink, LinkHost};
use owncord_text::{PlainTextLimits, sanitize_plain};

use crate::event::NoticeTarget;

/// Longest title, in characters.
pub const MAX_TITLE_CHARS: usize = 64;
/// Longest body, in characters.
pub const MAX_BODY_CHARS: usize = 180;

const TITLE: PlainTextLimits = PlainTextLimits {
    max_chars: MAX_TITLE_CHARS,
    single_line: true,
    max_combining_run: 2,
};
const BODY: PlainTextLimits = PlainTextLimits {
    max_chars: MAX_BODY_CHARS,
    single_line: true,
    max_combining_run: 2,
};
/// An author name inside the body, cut short so the text still shows.
const AUTHOR: PlainTextLimits = PlainTextLimits {
    max_chars: 32,
    single_line: true,
    max_combining_run: 2,
};

/// One notice per channel per server: a newer notice replaces the
/// channel's previous one, so live notices are bounded by the channels.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NoticeTag {
    /// The server key.
    pub server: Arc<str>,
    /// The channel.
    pub channel: ChannelId,
}

/// A notice ready to show: plain, bounded text and where a click leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// Which earlier notice this one replaces.
    pub tag: NoticeTag,
    /// Where a click leads.
    pub target: NoticeTarget,
    /// The headline, at most [`MAX_TITLE_CHARS`].
    pub title: String,
    /// One line, at most [`MAX_BODY_CHARS`].
    pub body: String,
}

/// Where a chat message was posted, for the title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place<'a> {
    /// A server channel, by name (without `#`).
    Channel(&'a str),
    /// A direct message conversation.
    Direct,
}

/// The parts of a message notice, as the server sent them (untrusted).
#[derive(Debug, Clone, Copy)]
pub struct MessageNotice<'a> {
    /// Where it was posted.
    pub place: Place<'a>,
    /// The author's display name.
    pub author: &'a str,
    /// The message text, already reduced to plain text by the caller.
    pub text: &'a str,
    /// The server's name, shown when more than one server is signed in.
    pub server_name: Option<&'a str>,
    /// The body for a message without text (attachments only), from the
    /// app's UI text table.
    pub no_text: &'a str,
}

impl MessageNotice<'_> {
    /// Builds the notice for `target`. Every part is sanitised and cut
    /// (REN-6, REN-8); empty text reads as `no_text`.
    pub fn build(&self, target: NoticeTarget) -> Notice {
        let author = sanitize_plain(self.author, AUTHOR);
        let headline = match self.place {
            Place::Channel(name) => format!("#{}", sanitize_plain(name, TITLE)),
            Place::Direct => author.to_string(),
        };
        let title = match self.server_name {
            Some(server) => format!("{headline} \u{b7} {}", sanitize_plain(server, TITLE)),
            None => headline,
        };
        let text = sanitize_plain(self.text, BODY);
        let text = if text.trim().is_empty() {
            sanitize_plain(self.no_text, BODY)
        } else {
            text
        };
        let body = match self.place {
            Place::Channel(_) => format!("{author}: {text}"),
            Place::Direct => text.into_owned(),
        };
        Notice {
            tag: NoticeTag {
                server: Arc::clone(&target.server),
                channel: target.channel,
            },
            target,
            title: sanitize_plain(&title, TITLE).into_owned(),
            body: sanitize_plain(&body, BODY).into_owned(),
        }
    }
}

impl NoticeTarget {
    /// The deep link a click opens (Windows toasts launch it): a message
    /// link when the notice names a message, else a channel link, always
    /// naming the server. `None` when the server key is not a valid link
    /// host.
    pub fn link(&self) -> Option<DeepLink> {
        let host = Some(LinkHost::new(&self.server)?);
        Some(match self.message {
            Some(message) => DeepLink::Message {
                channel: self.channel,
                message,
                host,
            },
            None => DeepLink::Channel {
                channel: self.channel,
                host,
            },
        })
    }
}

/// Escapes the three characters a notification server that advertises
/// `body-markup` reads as markup. `&` first, so an entity is not escaped
/// twice.
pub fn escape_body_markup(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    for c in body.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// Escapes the five XML metacharacters (Windows toast XML). `&` first.
pub fn escape_xml(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Shows and withdraws notices. One implementation per OS in
/// `owncord-platform`; a click is reported as a `PlatformEvent`. Calls never
/// block: an adapter queues the work on its own task.
pub trait Notifier: Send + Sync {
    /// Shows `notice`, replacing the previous notice with the same tag.
    fn show(&self, notice: Notice);
    /// Removes the notice with `tag`, where the OS allows it.
    fn withdraw(&self, tag: &NoticeTag);
}

/// A notifier that shows nothing (no notification service, tests).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoNotifier;

impl Notifier for NoNotifier {
    fn show(&self, _notice: Notice) {}
    fn withdraw(&self, _tag: &NoticeTag) {}
}

#[cfg(test)]
mod tests {
    use owncord_proto::{MessageId, SessionId};

    use super::*;

    fn target() -> NoticeTarget {
        NoticeTarget {
            session: SessionId::new(1).unwrap(),
            server: "chat.example.org:8443".into(),
            channel: ChannelId::new(4).unwrap(),
            message: MessageId::new(9),
        }
    }

    #[test]
    fn a_channel_notice_names_the_channel_and_the_author() {
        let n = MessageNotice {
            place: Place::Channel("general"),
            author: "Alice",
            text: "hello\nthere",
            server_name: None,
            no_text: "(attachment)",
        }
        .build(target());
        assert_eq!(n.title, "#general");
        assert_eq!(n.body, "Alice: hello there");
        assert_eq!(n.tag.channel, ChannelId::new(4).unwrap());
    }

    #[test]
    fn untrusted_parts_are_cut_and_stripped() {
        let long = "x".repeat(1000);
        let n = MessageNotice {
            place: Place::Direct,
            author: "Bob\u{202e}evil",
            text: &long,
            server_name: Some(&long),
            no_text: "",
        }
        .build(target());
        assert!(n.title.chars().count() <= MAX_TITLE_CHARS);
        assert!(n.body.chars().count() <= MAX_BODY_CHARS);
        assert!(!n.title.contains('\u{202e}'));
        let empty = MessageNotice {
            place: Place::Direct,
            author: "Bob",
            text: "  ",
            server_name: None,
            no_text: "(attachment)",
        }
        .build(target());
        assert_eq!(empty.body, "(attachment)");
    }

    #[test]
    fn markup_and_xml_escapes_do_not_double_escape() {
        assert_eq!(
            escape_body_markup("<b>&amp;</b>"),
            "&lt;b&gt;&amp;amp;&lt;/b&gt;"
        );
        assert_eq!(escape_xml("a\"'<&>"), "a&quot;&apos;&lt;&amp;&gt;");
    }

    #[test]
    fn a_click_link_names_the_message_and_the_server() {
        let link = target().link().unwrap();
        assert_eq!(
            link.format(),
            "owncord-next://message/4/9?host=chat.example.org%3A8443"
        );
        let mut channel_only = target();
        channel_only.message = None;
        assert_eq!(
            channel_only.link().unwrap().format(),
            "owncord-next://channel/4?host=chat.example.org%3A8443"
        );
    }
}
