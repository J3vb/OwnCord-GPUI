//! May the viewer post in a channel, and if not, why. Every message box
//! asks here, so they all say the same thing.
//!
//! The server's per-channel `can_send` decides. A timeout and the
//! new-member wait are folded into it (every channel's is false while one
//! runs), so they only explain a "no"; a DM carries no verdict, and there
//! the answer of the other channels counts. What the server did not say
//! never locks a box: the server still decides.

use crate::rows::{ChannelRow, ServerPolicies};
use owncord_proto::payloads::ChannelKind;

/// Why the viewer cannot post.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostingLock {
    /// A 1:1 DM with someone the viewer blocked.
    BlockedByMe,
    /// A 1:1 DM whose last send the server refused: it does not say who
    /// blocked whom.
    DmRefused,
    /// A moderator's timeout.
    TimedOut {
        /// When it ends, Unix ms.
        until_ms: i64,
    },
    /// The new-member wait.
    NewMember {
        /// When it ends, Unix ms.
        until_ms: i64,
    },
    /// The voice channel's text chat is off.
    VoiceChatOff,
    /// An announcement channel: only some may post.
    AnnouncementOnly,
    /// The viewer's roles do not allow it.
    NotAllowed,
}

/// What the answer depends on.
#[derive(Debug, Clone, Copy)]
pub struct PostingFacts<'a> {
    /// The channel (a thread's parent); `None` for a DM.
    pub channel: Option<&'a ChannelRow>,
    /// For a DM: some channel's `can_send` is true, so neither a timeout nor
    /// the new-member wait is in force.
    pub posts_elsewhere: bool,
    /// For a 1:1 DM: the viewer blocked the other person.
    pub blocked_by_me: bool,
    /// For a 1:1 DM: the server refused the last send in it.
    pub dm_refused: bool,
    /// When the viewer's own timeout ends, Unix ms.
    pub timeout_until_ms: Option<i64>,
    /// The server's policies.
    pub policies: &'a ServerPolicies,
    /// Now, Unix ms.
    pub now_ms: i64,
}

/// Whether the voice channel `c` has a text chat: its own setting, or else
/// the server's.
pub fn voice_chat_on(c: &ChannelRow, policies: &ServerPolicies) -> bool {
    c.text_chat.unwrap_or(policies.voice_text_chat)
}

/// Why the viewer cannot post, or `None` when they may.
pub fn posting_lock(f: PostingFacts<'_>) -> Option<PostingLock> {
    if f.blocked_by_me {
        return Some(PostingLock::BlockedByMe);
    }
    let can_send = f.channel.and_then(|c| c.can_send);
    let free = match f.channel {
        Some(_) => can_send == Some(true),
        None => f.posts_elsewhere,
    };
    let running = |until: Option<i64>| until.filter(|t| !free && *t > f.now_ms);
    if let Some(until_ms) = running(f.timeout_until_ms) {
        return Some(PostingLock::TimedOut { until_ms });
    }
    if let Some(until_ms) = running(f.policies.new_member_wait_until_ms) {
        return Some(PostingLock::NewMember { until_ms });
    }
    if f.dm_refused {
        return Some(PostingLock::DmRefused);
    }
    let c = f.channel?;
    if c.kind == ChannelKind::Voice && !voice_chat_on(c, f.policies) {
        return Some(PostingLock::VoiceChatOff);
    }
    (can_send == Some(false)).then_some(if c.kind == ChannelKind::Announcement {
        PostingLock::AnnouncementOnly
    } else {
        PostingLock::NotAllowed
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: &str, extra: &serde_json::Value) -> ChannelRow {
        let mut v = serde_json::json!({"id": 1, "name": "c", "type": kind, "position": 0});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        ChannelRow::from_wire(&serde_json::from_value(v).unwrap())
    }

    fn lock(
        channel: Option<&ChannelRow>,
        timeout: Option<i64>,
        wait: Option<i64>,
        elsewhere: bool,
    ) -> Option<PostingLock> {
        posting_lock(PostingFacts {
            channel,
            posts_elsewhere: elsewhere,
            blocked_by_me: false,
            dm_refused: false,
            timeout_until_ms: timeout,
            policies: &ServerPolicies {
                new_member_wait_until_ms: wait,
                ..ServerPolicies::default()
            },
            now_ms: 100,
        })
    }

    #[test]
    fn the_channels_own_verdict() {
        let yes = row("text", &serde_json::json!({"can_send": true}));
        let no = row("text", &serde_json::json!({"can_send": false}));
        let news = row("announcement", &serde_json::json!({"can_send": false}));
        let unsaid = row("text", &serde_json::json!({}));
        assert_eq!(lock(Some(&yes), None, None, true), None);
        assert_eq!(lock(Some(&unsaid), None, None, true), None);
        assert_eq!(
            lock(Some(&no), None, None, true),
            Some(PostingLock::NotAllowed)
        );
        assert_eq!(
            lock(Some(&news), None, None, true),
            Some(PostingLock::AnnouncementOnly)
        );
        assert_eq!(lock(None, None, None, false), None, "a DM says nothing");
    }

    #[test]
    fn a_block_locks_a_dm_and_the_viewers_own_comes_first() {
        let policies = ServerPolicies::default();
        let dm = |blocked_by_me, dm_refused, timeout_until_ms| {
            posting_lock(PostingFacts {
                channel: None,
                posts_elsewhere: false,
                blocked_by_me,
                dm_refused,
                timeout_until_ms,
                policies: &policies,
                now_ms: 100,
            })
        };
        assert_eq!(dm(true, true, Some(200)), Some(PostingLock::BlockedByMe));
        assert_eq!(dm(false, true, None), Some(PostingLock::DmRefused));
        assert_eq!(
            dm(false, true, Some(200)),
            Some(PostingLock::TimedOut { until_ms: 200 }),
            "the timeout is why it was refused"
        );
    }

    #[test]
    fn a_timeout_and_the_wait_explain_a_no_until_they_end() {
        let yes = row("text", &serde_json::json!({"can_send": true}));
        let no = row("text", &serde_json::json!({"can_send": false}));
        let timed = Some(PostingLock::TimedOut { until_ms: 200 });
        let wait = Some(PostingLock::NewMember { until_ms: 300 });
        assert_eq!(lock(Some(&no), Some(200), Some(300), false), timed);
        assert_eq!(lock(Some(&no), None, Some(300), false), wait);
        assert_eq!(lock(None, Some(200), None, false), timed, "in a DM too");
        // Over on this clock: the channel's own answer is left.
        assert_eq!(
            lock(Some(&no), Some(100), Some(99), false),
            Some(PostingLock::NotAllowed)
        );
        // The server lets the viewer post after all (an administrator, or a
        // wait that ended early).
        assert_eq!(lock(Some(&yes), Some(200), Some(300), true), None);
        assert_eq!(lock(None, Some(200), Some(300), true), None);
    }

    #[test]
    fn a_voice_channels_text_chat() {
        let own = |v: &str| {
            row(
                "voice",
                &serde_json::json!({"can_send": true, "text_chat": v}),
            )
        };
        let follows = row("voice", &serde_json::json!({"can_send": true}));
        let ask = |c: &ChannelRow, on: bool| {
            posting_lock(PostingFacts {
                channel: Some(c),
                posts_elsewhere: true,
                blocked_by_me: false,
                dm_refused: false,
                timeout_until_ms: None,
                policies: &ServerPolicies {
                    voice_text_chat: on,
                    ..ServerPolicies::default()
                },
                now_ms: 0,
            })
        };
        assert_eq!(ask(&own("off"), true), Some(PostingLock::VoiceChatOff));
        assert_eq!(ask(&own("on"), false), None);
        assert_eq!(ask(&follows, false), Some(PostingLock::VoiceChatOff));
        assert_eq!(ask(&follows, true), None);
    }
}
