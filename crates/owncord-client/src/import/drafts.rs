//! The text left unsent in the current client. It stays there, and is not
//! copied to a file of ours, until the first sign-in to its server here:
//! only then is there an account, and a key, to seal it for.
//! The format is ported from J3vb/OwnCord
//! `Client/src/lib/prefs/savedDrafts.ts` (AGPL-3.0).

use std::collections::BTreeMap;

use owncord_core::ReplyTo;
use owncord_proto::{ChannelId, MessageId, UserId};
use serde_json::Value;

use super::{Found, ImportState, ImportTarget, server_key};
use crate::gifs::Gif;
use crate::unsent::SavedDraft;

/// The drafts of one account, a JSON object by channel; host and user follow.
const DRAFTS: &str = "owncord:drafts:";
/// Most drafts of one account; the newest stay.
const MAX_DRAFTS: usize = 50;
/// The current client forgets a draft nobody came back to in this long.
const MAX_AGE_MS: f64 = 30.0 * 24.0 * 60.0 * 60.0 * 1_000.0;
/// Longest draft it keeps, in UTF-16 units.
const MAX_LENGTH: usize = 8_000;
/// Longest name kept of the person a draft replies to, in characters.
const MAX_NAME_CHARS: usize = 64;

/// Unsent text by our server key and account, the one changed last at the
/// end.
pub type FoundDrafts = BTreeMap<(String, UserId), Vec<(ChannelId, SavedDraft)>>;

pub(super) fn read(prefs: &BTreeMap<String, String>, now: jiff::Timestamp) -> FoundDrafts {
    #[expect(clippy::cast_precision_loss, reason = "milliseconds since 1970")]
    let now = now.as_millisecond() as f64;
    let mut all: BTreeMap<_, Vec<(f64, ChannelId, SavedDraft)>> = BTreeMap::new();
    for (name, json) in prefs {
        let Some((host, user)) = (name.strip_prefix(DRAFTS)).and_then(|n| n.rsplit_once(':'))
        else {
            continue;
        };
        let user = user.parse().ok().and_then(UserId::new);
        let (Some(user), Some((key, _)), Ok(Value::Object(channels))) =
            (user, server_key(host), serde_json::from_str(json))
        else {
            continue;
        };
        let drafts = channels.iter().filter_map(|(channel, saved)| {
            let channel = channel.parse().ok().and_then(ChannelId::new)?;
            let at = saved.get("savedAt")?.as_f64()?;
            (now - at < MAX_AGE_MS).then_some(())?;
            Some((at, channel, draft(saved)?))
        });
        all.entry((key, user)).or_default().extend(drafts);
    }
    all.into_iter()
        .map(|(account, mut drafts)| {
            drafts.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut newest: Vec<(ChannelId, SavedDraft)> = Vec::new();
            for (_, channel, draft) in drafts {
                if newest.len() < MAX_DRAFTS && newest.iter().all(|(c, _)| *c != channel) {
                    newest.push((channel, draft));
                }
            }
            newest.reverse();
            (account, newest)
        })
        .filter(|(_, drafts)| !drafts.is_empty())
        .collect()
}

/// One draft; `None` when nothing is in it.
fn draft(saved: &Value) -> Option<SavedDraft> {
    let text = saved.get("content")?.as_str()?;
    let reply = saved.get("replyTo").and_then(|r| {
        let id = r.get("messageId")?.as_i64().and_then(MessageId::new)?;
        let ping = r.get("ping").and_then(Value::as_bool).unwrap_or(true);
        let name = r.get("username")?.as_str()?.chars().take(MAX_NAME_CHARS);
        Some((ReplyTo { id, ping }, name.collect()))
    });
    let gif = saved.get("gif").and_then(|g| {
        let address = |name: &str| g.get(name)?.as_str();
        Gif::new(address("url")?, address("previewUrl")?, "")
    });
    let nothing = text.trim().is_empty() && gif.is_none();
    if nothing || text.encode_utf16().count() > MAX_LENGTH {
        return None;
    }
    Some(SavedDraft {
        text: text.to_owned(),
        // The current client forgets the picks of a saved draft as well.
        mentions: Vec::new(),
        reply,
        gif,
    })
}

impl ImportState {
    /// The servers `added` whose unsent text in `found` waits for the first
    /// sign-in.
    pub(super) fn wait_for_drafts(&self, added: &[String], found: &FoundDrafts) {
        self.change(|file| {
            let waiting = added
                .iter()
                .filter(|key| found.keys().any(|(server, _)| server == *key));
            file.drafts_wait.extend(waiting.cloned());
        });
    }

    fn drafts_done(&self, server: &str) -> bool {
        let mut waited = false;
        self.change(|file| waited = file.drafts_wait.remove(server));
        waited
    }
}

impl ImportTarget {
    /// What `user` had left unsent on `server` in the current client, at the
    /// first sign-in after the import brought that server. `found` is what
    /// was read last; before that the text goes on waiting.
    #[must_use]
    pub fn take_drafts(
        &self,
        found: Option<&Found>,
        server: &str,
        user: UserId,
    ) -> Vec<(ChannelId, SavedDraft)> {
        let Some(found) = found.filter(|_| self.state.drafts_done(server)) else {
            return Vec::new();
        };
        let account = (server.to_owned(), user);
        found.drafts.get(&account).cloned().unwrap_or_default()
    }

    /// `server` left the saved list: nothing waits for it any more.
    pub fn forget_drafts(&self, server: &str) {
        self.state.drafts_done(server);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const NOW: i64 = 1_800_000_000_000;
    const DAY: i64 = 24 * 60 * 60 * 1_000;

    fn found(entries: &[(&str, Value)]) -> FoundDrafts {
        let own = |(k, v): &(&str, Value)| ((*k).to_owned(), v.to_string());
        let now = jiff::Timestamp::from_millisecond(NOW).unwrap();
        read(&entries.iter().map(own).collect(), now)
    }

    fn of(key: &str, user: i64) -> (String, UserId) {
        (key.to_owned(), UserId::new(user).unwrap())
    }

    fn ch(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }

    fn text(t: &str) -> SavedDraft {
        SavedDraft {
            text: t.into(),
            ..SavedDraft::default()
        }
    }

    #[test]
    fn a_draft_comes_with_its_reply_and_gif() {
        let drafts = found(&[
            (
                "owncord:drafts:Chat.example.org:443:7",
                json!({
                    "5": {"content": "see you", "savedAt": NOW - 2,
                          "replyTo": {"messageId": 9, "username": "ann", "ping": false}},
                    "4": {"content": "", "savedAt": NOW - 3,
                          "gif": {"url": "https://klipy.com/a.gif",
                                  "previewUrl": "https://klipy.com/a-s.gif"}},
                    "3": {"content": "newest", "savedAt": NOW - 1},
                }),
            ),
            // The same server under another spelling, and another account.
            (
                "owncord:drafts:chat.example.org:7",
                json!({"3": {"content": "older", "savedAt": NOW - 9}}),
            ),
            (
                "owncord:drafts:chat.example.org:8",
                json!({"3": {"content": "not mine", "savedAt": NOW}}),
            ),
        ]);
        let mine = &drafts[&of("chat.example.org", 7)];
        let channels: Vec<_> = mine.iter().map(|(c, _)| *c).collect();
        assert_eq!(channels, [ch(4), ch(5), ch(3)], "the newest is last");
        assert!(mine[0].1.gif.is_some());
        let to = ReplyTo {
            id: MessageId::new(9).unwrap(),
            ping: false,
        };
        assert_eq!(mine[1].1.text, "see you");
        assert_eq!(mine[1].1.reply, Some((to, "ann".to_owned())));
        assert_eq!(mine[2].1, text("newest"));
        assert_eq!(
            drafts[&of("chat.example.org", 8)],
            [(ch(3), text("not mine"))]
        );
    }

    /// Edge case: the file is somebody else's. What the current client would
    /// not read back is left out.
    #[test]
    fn old_empty_long_and_damaged_drafts_stay_behind() {
        let draft = |t: &str, at: i64| json!({"content": t, "savedAt": at});
        let bad = json!({
            "1": draft("old", NOW - 30 * DAY),
            "2": draft(" ", NOW),
            "3": draft(&"x".repeat(MAX_LENGTH + 1), NOW),
            "4": {"content": 7, "savedAt": NOW},
            "5": {"content": "no time"},
            "0": draft("no channel", NOW),
            "x": draft("no channel", NOW),
            "6": {"content": "", "savedAt": NOW,
                  "gif": {"url": "https://elsewhere.example/a.gif", "previewUrl": ""}},
        });
        assert!(
            found(&[
                ("owncord:drafts:chat.example.org:7", bad),
                (
                    "owncord:drafts:chat.example.org:x",
                    json!({"1": draft("x", NOW)})
                ),
                ("owncord:drafts:chat.example.org", json!([])),
            ])
            .is_empty()
        );
        let many: serde_json::Map<_, _> = (1..=60)
            .map(|n| (n.to_string(), draft("x", NOW - n)))
            .collect();
        let drafts = found(&[("owncord:drafts:chat.example.org:7", Value::Object(many))]);
        let mine = &drafts[&of("chat.example.org", 7)];
        assert_eq!(mine.len(), MAX_DRAFTS);
        assert_eq!(mine.last().unwrap().0, ch(1), "the newest stay");
    }
}
