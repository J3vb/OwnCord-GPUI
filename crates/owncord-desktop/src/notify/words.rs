//! The words of the notices.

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
