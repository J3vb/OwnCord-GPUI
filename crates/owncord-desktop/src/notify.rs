//! Notification text, tags and the `Notifier` seam (design note
//! `docs/architecture-notes/platform.md` section 5, REN-8).
//!
//! The client decides *whether* to notify; this module decides *what the
//! notice says*, always as bounded plain text, and names the adapter trait
//! each OS implements in `owncord-platform`.

use std::sync::Arc;

use owncord_proto::ChannelId;
use owncord_text::PlainTextLimits;
use owncord_text::deep_link::{DeepLink, LinkHost};

use crate::event::NoticeTarget;
pub use owncord_platform::notify::NotifyOptions;

mod system;
mod targets;
mod words;

pub use system::{NoNotifier, Notifier, SystemNotifier};
pub use targets::REMEMBERED_TARGETS;
pub use words::{NoticeWords, plain_body};

/// Longest webhook name in a title, in characters: the title is cut at
/// [`MAX_TITLE_CHARS`], so a shorter name keeps the BOT mark in view.
pub const WEBHOOK_NAME_CHARS: usize = 32;

/// Longest title, in characters, before the `...` of a cut.
pub const MAX_TITLE_CHARS: usize = 80;
/// Longest body, in characters, before the `...` of a cut.
pub const MAX_BODY_CHARS: usize = 100;

/// A value inserted into a template: one line, bounded so the cut of the
/// whole text is the only cut that shows.
const VALUE: PlainTextLimits = PlainTextLimits {
    max_chars: 32_000,
    single_line: true,
    max_combining_run: 2,
};

/// One notice per channel per server, and one more for a call in it: a newer
/// notice replaces the previous one with the same tag, so live notices are
/// bounded by the channels.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NoticeTag {
    /// The server key.
    pub server: Arc<str>,
    /// The channel.
    pub channel: ChannelId,
    /// It is about a call there, not a message.
    pub call: bool,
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

/// Where a notice's message was posted, for the title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticePlace<'a> {
    /// A server channel, by name (without `#`).
    Channel(&'a str),
    /// A direct message conversation, by its name (no `#`).
    Direct(&'a str),
    /// A followed thread, named with its parent channel.
    Thread {
        /// The parent channel's name (without `#`).
        channel: &'a str,
        /// The thread's name.
        thread: &'a str,
    },
    /// A channel the client has no name for.
    Unknown(ChannelId),
}

/// What a notice is about, as the server sent it (untrusted).
#[derive(Debug, Clone, Copy)]
pub struct NoticeDraft<'a> {
    /// Where it was posted.
    pub place: NoticePlace<'a>,
    /// The author's shown name; `None` when not known.
    pub author: Option<&'a str>,
    /// The reader is mentioned (directly, or by `@everyone`).
    pub mentioned: bool,
    /// The message's visible words (see [`plain_body`]); empty for none.
    pub body: &'a str,
    /// How many attachments the message has.
    pub attachments: usize,
    /// The server's name, shown when more than one server is signed in.
    pub server_label: Option<&'a str>,
    /// Streamer mode: the notice names nothing.
    pub streamer: bool,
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

pub use owncord_platform::notify::escape_body_markup;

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

#[cfg(test)]
mod tests {
    use owncord_proto::{MessageId, SessionId};
    use owncord_text::RunKind;

    use super::system::{APP_KEY, clicked_event, notice_link, tag_key};
    use super::targets::Targets;
    use super::words::fill;
    use super::*;
    use crate::event::PlatformEvent;

    fn target() -> NoticeTarget {
        NoticeTarget {
            session: SessionId::new(1).unwrap(),
            server: "chat.example.org:8443".into(),
            channel: ChannelId::new(4).unwrap(),
            message: MessageId::new(9),
        }
    }

    fn draft<'a>(
        place: NoticePlace<'a>,
        author: Option<&'a str>,
        body: &'a str,
    ) -> NoticeDraft<'a> {
        NoticeDraft {
            place,
            author,
            mentioned: false,
            body,
            attachments: 0,
            server_label: None,
            streamer: false,
        }
    }

    fn build(d: &NoticeDraft<'_>) -> Notice {
        NoticeWords::default().notice(d, target())
    }

    #[test]
    fn titles_follow_the_current_clients_wording() {
        let channel = NoticePlace::Channel("general");
        let t = |d: NoticeDraft<'_>| build(&d).title;
        assert_eq!(t(draft(channel, Some("Ana"), "")), "Ana in #general");
        let mut d = draft(channel, Some("Ana"), "");
        d.mentioned = true;
        assert_eq!(t(d), "Ana mentioned you in #general");
        assert_eq!(t(draft(channel, None, "")), "New message in #general");
        d.author = None;
        assert_eq!(t(d), "You were mentioned in #general");
        let dm = draft(NoticePlace::Direct("Bob"), Some("Bob"), "hi");
        assert_eq!(t(dm), "Bob in Bob");
        let thread = NoticePlace::Thread {
            channel: "dev",
            thread: "plan",
        };
        assert_eq!(
            t(draft(thread, Some("Ana"), "")),
            "Ana in #dev \u{203a} plan"
        );
        let unknown = NoticePlace::Unknown(ChannelId::new(7).unwrap());
        assert_eq!(t(draft(unknown, None, "")), "New message in #Channel 7");
        let mut d = draft(channel, None, "");
        d.server_label = Some("Home");
        assert_eq!(t(d), "New message in #general \u{b7} Home");
    }

    #[test]
    fn a_template_is_filled_in_one_pass() {
        let evil = NoticeDraft {
            mentioned: false,
            ..draft(NoticePlace::Channel("{author}"), Some("{place}"), "")
        };
        assert_eq!(build(&evil).title, "{place} in #{author}");
        assert_eq!(
            fill("{x} {y} {z}", &[("x", "{y}"), ("y", "1")]),
            "{y} 1 {z}"
        );
    }

    #[test]
    fn title_and_body_are_cut_with_dots_and_stripped() {
        let long = "x".repeat(1000);
        let d = draft(
            NoticePlace::Direct("Bob\u{202e}evil\u{7}"),
            Some("Bob"),
            &long,
        );
        let n = build(&d);
        assert_eq!(n.body, format!("{}...", "x".repeat(MAX_BODY_CHARS)));
        assert_eq!(n.title, "Bob in Bobevil");
        let d = draft(NoticePlace::Channel(&long), Some("A"), "");
        let n = build(&d);
        assert_eq!(n.title.chars().count(), MAX_TITLE_CHARS + 3);
        assert!(n.title.ends_with("..."));
        let exact = "y".repeat(MAX_BODY_CHARS);
        assert_eq!(
            build(&draft(NoticePlace::Direct("B"), None, &exact)).body,
            exact
        );
    }

    #[test]
    fn an_attachment_only_body_counts_attachments() {
        let mut d = draft(NoticePlace::Channel("g"), Some("Ana"), "  ");
        d.attachments = 1;
        assert_eq!(build(&d).body, "sent an attachment");
        d.attachments = 3;
        assert_eq!(build(&d).body, "sent 3 attachments");
        d.attachments = 0;
        assert_eq!(build(&d).body, "");
    }

    #[test]
    fn streamer_mode_names_nothing() {
        let mut d = draft(NoticePlace::Channel("secret"), Some("Ana"), "private words");
        d.streamer = true;
        let n = build(&d);
        assert_eq!(
            (n.title.as_str(), n.body.as_str()),
            ("OwnCord", "New message")
        );
        assert_eq!(n.tag.channel, ChannelId::new(4).unwrap());
    }

    #[test]
    fn streamer_mode_names_no_caller() {
        let said = |missed, streamer| {
            let n = NoticeWords::default().call("Ana", missed, Some("Home"), streamer, target());
            assert!(n.tag.call);
            (n.title, n.body)
        };
        let pair = |title: &str, body: &str| (title.to_owned(), body.to_owned());
        assert_eq!(
            said(false, false),
            pair("Ana is calling you \u{b7} Home", "Voice call")
        );
        assert_eq!(said(false, true), pair("OwnCord", "Incoming call"));
        assert_eq!(said(true, true), pair("OwnCord", "Missed call"));
    }

    fn body_of(text: &str) -> String {
        let token = |kind: &RunKind| match kind {
            RunKind::UserMention(Some(id)) if id.get() == 5 => Some("@Ana".to_owned()),
            RunKind::Timestamp { .. } => Some("noon".to_owned()),
            _ => None,
        };
        plain_body(&owncord_text::parse(text), "Spoiler", &token)
    }

    #[test]
    fn a_body_is_the_visible_words() {
        assert_eq!(body_of("hello\n\n  there"), "hello there");
        assert_eq!(body_of("**bold** and `code`"), "bold and code");
        assert_eq!(
            body_of("see ||secret|| and ||more||"),
            "see Spoiler and Spoiler"
        );
        assert_eq!(body_of("||a **b** c||"), "Spoiler");
        assert_eq!(body_of("hi <@5> and <@6>"), "hi @Ana and <@6>");
        assert_eq!(
            body_of("at <t:1700000000:t>, ||<t:5>||"),
            "at noon, Spoiler"
        );
        assert_eq!(body_of("# Title\n> quote\n- item"), "Title quote item");
        assert_eq!(body_of(""), "");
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

    #[test]
    fn a_webhook_byline_is_cleaned_cut_and_marked() {
        let words = NoticeWords::default();
        assert_eq!(words.webhook_author("Deploy\u{202e}bot"), "Deploybot (BOT)");
        assert_eq!(words.webhook_author(" \u{7} "), "Webhook (BOT)");
        let long = "x".repeat(40);
        let shown = words.webhook_author(&long);
        assert_eq!(shown, format!("{}\u{2026} (BOT)", "x".repeat(31)));
        assert_eq!(
            words.webhook_author(&"y".repeat(32)),
            format!("{} (BOT)", "y".repeat(32))
        );
    }

    #[test]
    fn a_toast_link_keeps_its_route_and_carries_the_token() {
        let link = target().link().unwrap();
        let launch = notice_link(&link, "abc123");
        assert_eq!(
            owncord_text::deep_link::notice_token(&launch),
            Some("abc123")
        );
        assert_eq!(owncord_text::deep_link::parse(&launch).unwrap(), link);
    }

    #[test]
    fn a_click_on_what_the_app_said_brings_it_forward() {
        let targets = Targets::default();
        let t = target();
        targets.remember("a\u{1f}4".into(), "x".into(), t.clone());
        assert_eq!(
            clicked_event(APP_KEY, &targets),
            Some(PlatformEvent::Activate)
        );
        assert_eq!(
            clicked_event("a\u{1f}4", &targets),
            Some(PlatformEvent::NotificationActivated(t))
        );
        assert_eq!(clicked_event("gone", &targets), None);
    }

    #[test]
    fn a_tag_key_names_server_and_channel_and_targets_keep_the_newest() {
        let t = target();
        let tag = NoticeTag {
            server: Arc::clone(&t.server),
            channel: t.channel,
            call: false,
        };
        let key = tag_key(&tag);
        assert_eq!(&*key, format!("{}\u{1f}{}", t.server, t.channel.get()));
        let call = NoticeWords::default().call("Ana", false, None, false, t.clone());
        assert_ne!(
            tag_key(&call.tag),
            key,
            "a message leaves the call's notice"
        );
        let targets = Targets::default();
        targets.remember(Arc::clone(&key), "first".into(), t.clone());
        let newer = NoticeTarget {
            message: MessageId::new(99),
            ..t.clone()
        };
        targets.remember(Arc::clone(&key), "second".into(), newer.clone());
        assert_eq!(targets.get(&key), Some(newer.clone()));
        assert_eq!(targets.clicked("second"), Some(newer.clone()));
        assert_eq!(targets.clicked("first"), None, "a replaced notice is gone");
        let other = NoticeTarget {
            server: "elsewhere:8443".into(),
            ..t.clone()
        };
        targets.remember("elsewhere".into(), "third".into(), other.clone());
        targets.forget_server(&t.server);
        assert_eq!(targets.clicked("second"), None);
        assert_eq!(targets.get("elsewhere"), Some(other), "another server's");
        for n in 0..REMEMBERED_TARGETS {
            targets.remember(format!("other {n}").into(), format!("t{n}"), t.clone());
        }
        assert_eq!(
            targets.get("elsewhere"),
            None,
            "the oldest is forgotten past the cap"
        );
        targets.forget("other 5");
        assert_eq!(targets.get("other 5"), None);
    }
}
