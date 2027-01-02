//! What is kept of the outbox across a restart, and who is told of changes.

use super::*;
use crate::rows::{FailReason, rich_of};
use owncord_proto::{ChannelId, ClientMessageId};
use std::sync::Arc;

/// An entry as it is kept across a restart (section 4.6).
#[derive(Clone, PartialEq, Eq)]
pub struct StoredSend {
    /// Its id, never minted again.
    pub id: ClientMessageId,
    /// The channel, DM or thread.
    pub channel: ChannelId,
    /// The text.
    pub content: Arc<str>,
    /// The message it replies to.
    pub reply: Option<ReplyTo>,
}

impl std::fmt::Debug for StoredSend {
    /// Ids and sizes only, never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredSend")
            .field("id", &self.id)
            .field("channel", &self.channel)
            .field("content_len", &self.content.len())
            .finish_non_exhaustive()
    }
}

/// Keeps the outbox's entries for the next run.
pub trait UnsentSink: Send + Sync + 'static {
    /// The entries now, oldest first. Called after every entry that comes
    /// or goes; must not block.
    fn save(&self, sends: Vec<StoredSend>);
}

/// A session's kept entries: what the last run left and where changes go.
#[derive(Clone)]
pub struct Unsent {
    /// Left by the last run, oldest first.
    pub seed: Vec<StoredSend>,
    /// Where the outbox reports its entries.
    pub sink: Arc<dyn UnsentSink>,
}

impl std::fmt::Debug for Unsent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unsent")
            .field("seed", &self.seed.len())
            .finish_non_exhaustive()
    }
}

impl Outbox {
    /// Takes over what the last run left, as failed entries the user may
    /// retry, and reports every later change to the sink. Entries past the
    /// limits, empty, too long or already here are left out.
    pub fn restore(&mut self, unsent: Unsent) {
        for s in unsent.seed {
            let known = self.entries.iter().any(|e| e.id == s.id);
            let empty = s.content.trim().is_empty();
            if known || empty || self.admit(&s.content).is_err() {
                continue;
            }
            self.entries.push_back(Entry {
                id: s.id,
                channel: s.channel,
                rich: rich_of(&s.content),
                content: s.content,
                reply: s.reply,
                files: Arc::default(),
                sticker: None,
                files_until: None,
                held: false,
                state: EntryState::Failed(FailReason::Recovered),
                request: None,
                written_at: None,
                resends: 0,
                reminted: false,
                // The last run may have written it: its id stays.
                sent: true,
                owed: false,
                queued: false,
                asked: None,
            });
        }
        self.kept = Some(unsent.sink);
    }

    /// A message with files is left out: the next run has no files to send
    /// with it, and Retry would send it without them. So is a sticker, which
    /// is one click to send again.
    pub(super) fn keep(&self) {
        let Some(sink) = &self.kept else {
            return;
        };
        sink.save(
            self.entries
                .iter()
                .filter(|e| e.files.is_empty() && e.sticker.is_none())
                .map(|e| StoredSend {
                    id: e.id,
                    channel: e.channel,
                    content: Arc::clone(&e.content),
                    reply: e.reply,
                })
                .collect(),
        );
    }
}
