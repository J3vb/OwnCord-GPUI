//! Notification text, tags and the `Notifier` seam (design note
//! `docs/architecture-notes/platform.md` section 5, REN-8).
//!
//! The client decides *whether* to notify; this module decides *what the
//! notice says*, always as bounded plain text, and names the adapter trait
//! each OS implements in `owncord-platform`.

use std::sync::{Arc, Mutex, PoisonError};

use owncord_proto::ChannelId;
use owncord_text::deep_link::{DeepLink, LinkHost};
use owncord_text::{PlainTextLimits, sanitize_plain};

pub use owncord_platform::notify::NotifyOptions;
#[cfg(any(target_os = "linux", windows))]
use owncord_platform::notify::OsNotice;

use crate::event::{NoticeTarget, PlatformEvent, PlatformEventSender};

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

/// How many notice targets a click can still reach, newest kept.
pub const REMEMBERED_TARGETS: usize = owncord_platform::notify::REMEMBERED_NOTICES;

/// The OS key of a tag: server key and channel id. A server key holds no
/// control characters, so the separator cannot be forged.
fn tag_key(tag: &NoticeTag) -> Arc<str> {
    format!("{}\u{1f}{}", tag.server, tag.channel.get()).into()
}

/// Where a click on each live notice leads, newest last.
#[derive(Debug, Default)]
struct Targets(Mutex<Vec<(Arc<str>, NoticeTarget)>>);

impl Targets {
    fn remember(&self, key: Arc<str>, target: NoticeTarget) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|(k, _)| *k != key);
        all.push((key, target));
        if all.len() > REMEMBERED_TARGETS {
            all.remove(0);
        }
    }

    fn forget(&self, key: &str) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|(k, _)| &**k != key);
    }

    fn get(&self, key: &str) -> Option<NoticeTarget> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.iter()
            .find(|(k, _)| &**k == key)
            .map(|(_, t)| t.clone())
    }
}

#[cfg(target_os = "linux")]
type OsAdapter = owncord_platform::notify::BusNotifier;
#[cfg(windows)]
type OsAdapter = owncord_platform::notify::ToastNotifier;

/// The OS notifier: shows [`Notice`]s through `owncord-platform`. A click
/// becomes [`PlatformEvent::NotificationActivated`] on Linux; on Windows
/// the toast launches its `owncord-next://` link, which arrives as a later
/// launch (design note section 5).
#[derive(Debug)]
pub struct SystemNotifier {
    #[cfg(any(target_os = "linux", windows))]
    os: OsAdapter,
    targets: Arc<Targets>,
}

impl SystemNotifier {
    /// Connects to the OS notification service. `None` where there is none;
    /// the app then uses [`NoNotifier`].
    pub async fn start(options: NotifyOptions, events: PlatformEventSender) -> Option<Self> {
        let targets = Arc::new(Targets::default());
        let lookup = Arc::clone(&targets);
        let on_click: owncord_platform::notify::ClickHandler = Arc::new(move |key| {
            if let Some(target) = lookup.get(&key) {
                events.offer(PlatformEvent::NotificationActivated(target));
            }
        });
        #[cfg(target_os = "linux")]
        let os = OsAdapter::connect(options, on_click).await;
        #[cfg(windows)]
        let os = {
            drop(on_click);
            OsAdapter::start(options)
        };
        #[cfg(any(target_os = "linux", windows))]
        match os {
            Ok(os) => Some(Self { os, targets }),
            Err(e) => {
                tracing::info!(error = %e, "notifications are off");
                None
            }
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = (options, on_click, targets);
            None
        }
    }
}

impl Notifier for SystemNotifier {
    fn show(&self, notice: Notice) {
        let key = tag_key(&notice.tag);
        let launch = notice.target.link().map(|l| l.format());
        self.targets.remember(Arc::clone(&key), notice.target);
        #[cfg(any(target_os = "linux", windows))]
        if !self.os.show(OsNotice {
            tag: key,
            title: notice.title,
            body: notice.body,
            launch,
        }) {
            tracing::debug!("a notice was dropped: the queue is full");
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = (key, launch, notice.title, notice.body);
    }

    fn withdraw(&self, tag: &NoticeTag) {
        let key = tag_key(tag);
        self.targets.forget(&key);
        #[cfg(any(target_os = "linux", windows))]
        if !self.os.withdraw(key) {
            tracing::debug!("a withdrawal was dropped: the queue is full");
        }
    }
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

    #[test]
    fn a_tag_key_names_server_and_channel_and_targets_keep_the_newest() {
        let t = target();
        let tag = NoticeTag {
            server: Arc::clone(&t.server),
            channel: t.channel,
        };
        let key = tag_key(&tag);
        assert_eq!(&*key, format!("{}\u{1f}{}", t.server, t.channel.get()));
        let targets = Targets::default();
        targets.remember(Arc::clone(&key), t.clone());
        let newer = NoticeTarget {
            message: MessageId::new(99),
            ..t.clone()
        };
        targets.remember(Arc::clone(&key), newer.clone());
        assert_eq!(targets.get(&key), Some(newer));
        for n in 0..REMEMBERED_TARGETS {
            targets.remember(format!("other {n}").into(), t.clone());
        }
        assert_eq!(
            targets.get(&key),
            None,
            "the oldest is forgotten past the cap"
        );
        targets.forget("other 5");
        assert_eq!(targets.get("other 5"), None);
    }
}
