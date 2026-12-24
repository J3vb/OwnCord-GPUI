//! The words of a notice: templates filled and names cleaned and cut.

use std::sync::Arc;

use owncord_proto::UserId;

use owncord_text::{RichText, RunKind, sanitize_plain};

use super::{
    MAX_BODY_CHARS, MAX_TITLE_CHARS, Notice, NoticeDraft, NoticePlace, NoticeTag, VALUE,
    WEBHOOK_NAME_CHARS,
};
use crate::event::NoticeTarget;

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
    /// The body of a call's notice in streamer mode.
    pub streamer_call: String,
    /// The same for a call that was missed.
    pub streamer_missed_call: String,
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
            streamer_call: "Incoming call".into(),
            streamer_missed_call: "Missed call".into(),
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
pub(super) fn fill(template: &str, values: &[(&str, &str)]) -> String {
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
    /// was `missed`. In streamer mode it names nobody and no server.
    pub fn call(
        &self,
        name: &str,
        missed: bool,
        server_label: Option<&str>,
        streamer: bool,
        target: NoticeTarget,
    ) -> Notice {
        let (template, streamer_body) = if missed {
            (&self.missed_call, &self.streamer_missed_call)
        } else {
            (&self.calling, &self.streamer_call)
        };
        let (title, body) = if streamer {
            (self.streamer_title.clone(), streamer_body)
        } else {
            let title = fill(template, &[("name", &clean(name))]);
            let title = match server_label {
                Some(server) => format!("{title} \u{b7} {}", clean(server)),
                None => title,
            };
            (title, &self.voice_call)
        };
        Notice {
            tag: NoticeTag {
                server: Arc::clone(&target.server),
                channel: target.channel,
                call: true,
            },
            target,
            title: cut(&title, MAX_TITLE_CHARS),
            body: body.clone(),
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
