//! Notification text, tags and the `Notifier` seam (design note
//! `docs/architecture-notes/platform.md` section 5, REN-8).
//!
//! The client decides *whether* to notify; this module decides *what the
//! notice says*, always as bounded plain text, and names the adapter trait
//! each OS implements in `owncord-platform`.

use std::sync::{Arc, Mutex, PoisonError};

use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_text::deep_link::{DeepLink, LinkHost, NOTICE_PARAM};
use owncord_text::{PlainTextLimits, RichText, RunKind, sanitize_plain};

pub use owncord_platform::notify::NotifyOptions;
#[cfg(any(target_os = "linux", windows))]
use owncord_platform::notify::OsNotice;

use crate::event::{NoticeTarget, PlatformEvent, PlatformEventSender};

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

/// The words of a notice, from the app's text table. Templates hold
/// `{author}`, `{place}` (also `{channel}`), `{thread}`, `{id}` and
/// `{count}`; each is filled in one pass, so a name that contains a
/// placeholder is not expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeWords {
    /// "{author} in {place}".
    pub in_place: String,
    /// "{author} mentioned you in {place}".
    pub mentioned: String,
    /// "New message in {place}".
    pub new_in: String,
    /// "You were mentioned in {place}".
    pub mentioned_in: String,
    /// "{channel} › {thread}", `{channel}` already carrying its `#`.
    pub in_thread: String,
    /// "Channel {id}", the name of a channel the client does not know.
    pub channel_fallback: String,
    /// The label that stands for a hidden spoiler.
    pub spoiler: String,
    /// "sent an attachment" (one).
    pub attachment_one: String,
    /// "sent {count} attachments" (any other count).
    pub attachment_other: String,
    /// The title in streamer mode.
    pub streamer_title: String,
    /// The body in streamer mode.
    pub streamer_body: String,
    /// "{name} (BOT)": a webhook's byline, marked as the message row marks it.
    pub webhook_tagged: String,
    /// "Webhook", the byline of a webhook whose name is empty.
    pub webhook_unknown: String,
    /// "{name} is calling you".
    pub calling: String,
    /// "Missed call from {name}".
    pub missed_call: String,
    /// "Voice call", the body of a call's notice.
    pub voice_call: String,
}

impl Default for NoticeWords {
    /// The current client's English text.
    fn default() -> Self {
        Self {
            in_place: "{author} in {place}".into(),
            mentioned: "{author} mentioned you in {place}".into(),
            new_in: "New message in {place}".into(),
            mentioned_in: "You were mentioned in {place}".into(),
            in_thread: "{channel} \u{203a} {thread}".into(),
            channel_fallback: "Channel {id}".into(),
            spoiler: "Spoiler".into(),
            attachment_one: "sent an attachment".into(),
            attachment_other: "sent {count} attachments".into(),
            streamer_title: "OwnCord".into(),
            streamer_body: "New message".into(),
            webhook_tagged: "{name} (BOT)".into(),
            webhook_unknown: "Webhook".into(),
            calling: "{name} is calling you".into(),
            missed_call: "Missed call from {name}".into(),
            voice_call: "Voice call".into(),
        }
    }
}

/// Fills `{key}` placeholders of `template` in one pass: a value is never
/// scanned again, and an unknown `{...}` stays as written.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(rest.get(..open).unwrap_or_default());
        let tail = rest.get(open..).unwrap_or_default();
        let hit = values.iter().find_map(|(key, value)| {
            let after = tail
                .strip_prefix('{')?
                .strip_prefix(key)?
                .strip_prefix('}')?;
            Some((*value, after))
        });
        match hit {
            Some((value, after)) => {
                out.push_str(value);
                rest = after;
            }
            None => {
                out.push('{');
                rest = tail.get(1..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out
}

/// One inserted value: control and bidi characters stripped, on one line.
fn clean(value: &str) -> String {
    sanitize_plain(value, VALUE).into_owned()
}

/// Cuts `text` to `max` characters and appends `...` when it was longer.
fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}...", text.get(..end).unwrap_or_default()),
        None => text.to_owned(),
    }
}

impl NoticeWords {
    /// The place as the title names it: `#channel`, `#parent › thread` or
    /// the conversation's name.
    fn place_label(&self, place: NoticePlace<'_>) -> String {
        match place {
            NoticePlace::Channel(name) => format!("#{}", clean(name)),
            NoticePlace::Direct(name) => clean(name),
            NoticePlace::Thread { channel, thread } => fill(
                &self.in_thread,
                &[
                    ("channel", &format!("#{}", clean(channel))),
                    ("thread", &clean(thread)),
                ],
            ),
            NoticePlace::Unknown(id) => {
                format!(
                    "#{}",
                    fill(&self.channel_fallback, &[("id", &id.to_string())])
                )
            }
        }
    }

    /// A webhook's byline for the title: its name cleaned, cut to
    /// [`WEBHOOK_NAME_CHARS`] with `…`, and marked BOT. The name is chosen by
    /// whatever posted, so the mark is what tells it from a member.
    pub fn webhook_author(&self, name: &str) -> String {
        let cleaned = clean(name);
        let name = match cleaned.trim() {
            "" => self.webhook_unknown.as_str(),
            n => n,
        };
        let shown = if name.chars().count() > WEBHOOK_NAME_CHARS {
            let mut short: String = name.chars().take(WEBHOOK_NAME_CHARS - 1).collect();
            short.push('\u{2026}');
            short
        } else {
            name.to_owned()
        };
        fill(&self.webhook_tagged, &[("name", &shown)])
    }

    fn title(&self, draft: &NoticeDraft<'_>) -> String {
        let place = self.place_label(draft.place);
        let template = match (draft.author, draft.mentioned) {
            (Some(_), true) => &self.mentioned,
            (Some(_), false) => &self.in_place,
            (None, true) => &self.mentioned_in,
            (None, false) => &self.new_in,
        };
        let author = clean(draft.author.unwrap_or_default());
        let title = fill(
            template,
            &[("author", &author), ("place", &place), ("channel", &place)],
        );
        match draft.server_label {
            Some(server) => format!("{title} \u{b7} {}", clean(server)),
            None => title,
        }
    }

    fn body(&self, draft: &NoticeDraft<'_>) -> String {
        let text = clean(draft.body);
        let text = text.trim();
        if !text.is_empty() || draft.attachments == 0 {
            return text.to_owned();
        }
        let template = if draft.attachments == 1 {
            &self.attachment_one
        } else {
            &self.attachment_other
        };
        fill(template, &[("count", &draft.attachments.to_string())])
    }

    /// Builds the notice for `target`: each inserted value is sanitised,
    /// then title and body are cut to [`MAX_TITLE_CHARS`] and
    /// [`MAX_BODY_CHARS`] with `...`. Streamer mode swaps in its own words.
    pub fn notice(&self, draft: &NoticeDraft<'_>, target: NoticeTarget) -> Notice {
        let (title, body) = if draft.streamer {
            (self.streamer_title.clone(), self.streamer_body.clone())
        } else {
            (self.title(draft), self.body(draft))
        };
        Notice {
            tag: NoticeTag {
                server: Arc::clone(&target.server),
                channel: target.channel,
                call: false,
            },
            target,
            title: cut(&title, MAX_TITLE_CHARS),
            body: cut(&body, MAX_BODY_CHARS),
        }
    }

    /// Builds the notice of a call in the DM of `target`, treated as
    /// [`Self::notice`] treats a message's: `name` rings, or rang when it
    /// was `missed`.
    pub fn call(
        &self,
        name: &str,
        missed: bool,
        server_label: Option<&str>,
        target: NoticeTarget,
    ) -> Notice {
        let template = if missed {
            &self.missed_call
        } else {
            &self.calling
        };
        let title = fill(template, &[("name", &clean(name))]);
        let title = match server_label {
            Some(server) => format!("{title} \u{b7} {}", clean(server)),
            None => title,
        };
        Notice {
            tag: NoticeTag {
                server: Arc::clone(&target.server),
                channel: target.channel,
                call: true,
            },
            target,
            title: cut(&title, MAX_TITLE_CHARS),
            body: self.voice_call.clone(),
        }
    }
}

/// The visible words of a message for a notice: each spoiler is its label
/// (once per spoiler), a user mention is `@name` (the run text when the
/// name is unknown), blocks are joined by a space and whitespace is
/// collapsed.
pub fn plain_body(
    rich: &RichText,
    spoiler_label: &str,
    user_name: &dyn Fn(UserId) -> Option<String>,
) -> String {
    rich.one_line(spoiler_label, |run| match &run.kind {
        RunKind::UserMention(Some(id)) => user_name(*id).map(|n| format!("@{n}")),
        _ => None,
    })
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
    /// The target of the live notice whose link carried `token`.
    fn clicked(&self, _token: &str) -> Option<NoticeTarget> {
        None
    }

    /// Shows `notice`, replacing the previous notice with the same tag.
    fn show(&self, notice: Notice);
    /// Removes the notice with `tag`, where the OS allows it.
    fn withdraw(&self, tag: &NoticeTag);
    /// Removes every notice of `session`, as [`Self::withdraw`] does.
    fn withdraw_session(&self, _session: SessionId) {}
    /// Tells the user something about the app itself; a click brings the
    /// window forward. Returns whether it could be shown.
    fn tell(&self, _title: &str, _body: &str) -> bool {
        false
    }
}

/// A notifier that shows nothing (no notification service, tests).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoNotifier;

impl Notifier for NoNotifier {
    fn show(&self, _notice: Notice) {}
    fn withdraw(&self, _tag: &NoticeTag) {}
}

/// The link a toast launches: `link`, which names its server, with the
/// notice's `token`.
fn notice_link(link: &DeepLink, token: &str) -> String {
    format!("{}&{NOTICE_PARAM}={token}", link.format())
}

/// How many notice targets a click can still reach, newest kept.
pub const REMEMBERED_TARGETS: usize = owncord_platform::notify::REMEMBERED_NOTICES;

/// The OS key of what the app says about itself. A server's notice has the
/// separator of [`tag_key`] in its key, so it cannot be this one.
const APP_KEY: &str = "app";

/// The OS key of a tag: server key, channel id and what it is about. A
/// server key holds no control characters, so the separator cannot be forged.
fn tag_key(tag: &NoticeTag) -> Arc<str> {
    let about = if tag.call { "\u{1f}call" } else { "" };
    format!("{}\u{1f}{}{about}", tag.server, tag.channel.get()).into()
}

/// One live notice: its tag's key, the token in its link and where a click
/// leads.
#[derive(Debug)]
struct Live {
    key: Arc<str>,
    token: String,
    target: NoticeTarget,
}

/// Where a click on each live notice leads, newest last.
#[derive(Debug, Default)]
struct Targets(Mutex<Vec<Live>>);

impl Targets {
    fn remember(&self, key: Arc<str>, token: String, target: NoticeTarget) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|n| n.key != key);
        all.push(Live { key, token, target });
        if all.len() > REMEMBERED_TARGETS {
            all.remove(0);
        }
    }

    fn forget(&self, key: &str) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|n| &*n.key != key);
    }

    /// Forgets the notices of `session` and gives their keys.
    fn forget_session(&self, session: SessionId) -> Vec<Arc<str>> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let gone = all.extract_if(.., |n| n.target.session == session);
        gone.map(|n| n.key).collect()
    }

    fn get(&self, key: &str) -> Option<NoticeTarget> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.iter()
            .find(|n| &*n.key == key)
            .map(|n| n.target.clone())
    }

    fn clicked(&self, token: &str) -> Option<NoticeTarget> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.iter()
            .find(|n| n.token == token)
            .map(|n| n.target.clone())
    }
}

/// What a click on the notice with `key` asks of the app, if it is known.
fn clicked_event(key: &str, targets: &Targets) -> Option<PlatformEvent> {
    if key == APP_KEY {
        return Some(PlatformEvent::Activate);
    }
    (targets.get(key)).map(PlatformEvent::NotificationActivated)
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
        let on_click: owncord_platform::notify::ClickHandler = Arc::new(move |key, token| {
            if let Some(event) = clicked_event(&key, &lookup) {
                if let Some(token) = token {
                    events.offer(PlatformEvent::FocusToken(token));
                }
                events.offer(event);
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
    fn clicked(&self, token: &str) -> Option<NoticeTarget> {
        self.targets.clicked(token)
    }

    fn show(&self, notice: Notice) {
        let key = tag_key(&notice.tag);
        let token = uuid::Uuid::new_v4().simple().to_string();
        let launch = notice.target.link().map(|l| notice_link(&l, &token));
        self.targets
            .remember(Arc::clone(&key), token, notice.target);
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
        if !self.os.withdraw(vec![key]) {
            tracing::debug!("a withdrawal was dropped: the queue is full");
        }
    }

    fn withdraw_session(&self, session: SessionId) {
        let keys = self.targets.forget_session(session);
        #[cfg(any(target_os = "linux", windows))]
        if !keys.is_empty() && !self.os.withdraw(keys) {
            tracing::debug!("a withdrawal was dropped: the queue is full");
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        drop(keys);
    }

    fn tell(&self, title: &str, body: &str) -> bool {
        #[cfg(any(target_os = "linux", windows))]
        return self.os.show(OsNotice {
            tag: APP_KEY.into(),
            title: title.to_owned(),
            body: body.to_owned(),
            // A link that names nothing: the launch brings the window forward.
            launch: Some(format!("{}://", owncord_text::deep_link::SCHEME)),
        });
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = (title, body);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_proto::MessageId;

    use super::*;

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

    fn body_of(text: &str) -> String {
        let names = |id: UserId| (id.get() == 5).then(|| "Ana".to_owned());
        plain_body(&owncord_text::parse(text), "Spoiler", &names)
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
        let call = NoticeWords::default().call("Ana", false, None, t.clone());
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
            session: SessionId::new(2).unwrap(),
            ..t.clone()
        };
        targets.remember("elsewhere".into(), "third".into(), other.clone());
        assert_eq!(targets.forget_session(t.session), [Arc::clone(&key)]);
        assert_eq!(targets.clicked("second"), None);
        assert_eq!(targets.get("elsewhere"), Some(other), "another session's");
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
