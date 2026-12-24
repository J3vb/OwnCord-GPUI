//! Forwarding a message: where it may go, and the run over the targets
//! picked. The sending itself is the view's.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/messaging/{forwardTargets,forwardSend}.ts`.

use std::sync::Arc;

use owncord_client::types::{
    ActionOutcome, ChannelId, ChannelKind, ClientMessageId, ForwardAction, MessageId, SessionId,
};

use crate::channels::tree::ChannelGroup;
use crate::direct::messages::DmEntry;
use crate::people::blocks::Blocks;

/// The most targets of one run. The server takes one target per request.
pub const MAX_FORWARD_TARGETS: usize = 5;

/// What a target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    /// A text or announcement channel.
    Channel(ChannelKind),
    /// A DM; `true` for a group.
    Dm(bool),
}

/// A place a message can be forwarded to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardTarget {
    /// The channel or DM.
    pub id: ChannelId,
    /// Its name.
    pub name: Arc<str>,
    /// What it is.
    pub kind: TargetKind,
    /// The channel's category.
    pub category: Option<Arc<str>>,
}

/// What matters about the message being forwarded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForwardSource {
    /// Its channel is labelled age-restricted.
    pub labelled: bool,
    /// It has files.
    pub files: bool,
}

/// Where `source` may go, channels in sidebar order and then the DMs. The
/// server refuses everything left out here: a channel the viewer cannot post
/// (or attach files) in, a labelled one they did not open yet, any place that
/// is not labelled for a message from one that is, and a DM with somebody
/// they blocked.
pub fn forward_targets(
    groups: &[ChannelGroup],
    dms: &[DmEntry],
    blocks: &Blocks,
    session: SessionId,
    source: ForwardSource,
) -> Vec<ForwardTarget> {
    let mut out = Vec::new();
    for group in groups {
        for c in &group.channels {
            let may = matches!(c.kind, ChannelKind::Text | ChannelKind::Announcement)
                && c.can_send != Some(false)
                && !(source.files && c.can_attach == Some(false))
                && (!c.nsfw || c.nsfw_acknowledged)
                && (!source.labelled || c.nsfw);
            if may {
                out.push(ForwardTarget {
                    id: c.id,
                    name: Arc::clone(&c.name),
                    kind: TargetKind::Channel(c.kind),
                    category: group.name.clone(),
                });
            }
        }
    }
    if source.labelled {
        return out;
    }
    let open = |d: &&DmEntry| {
        d.row.is_group || !(d.row.peers.iter()).any(|p| blocks.is_blocked(session, p.id))
    };
    out.extend(dms.iter().filter(open).map(|d| ForwardTarget {
        id: d.row.id,
        name: Arc::clone(&d.title),
        kind: TargetKind::Dm(d.row.is_group),
        category: None,
    }));
    out
}

/// The `targets` whose name holds `query`: those that start with it first.
pub fn find_targets(targets: &[ForwardTarget], query: &str) -> Vec<ForwardTarget> {
    let query = query.trim().to_lowercase();
    let at = |t: &ForwardTarget| t.name.to_lowercase().find(&query);
    let mut out: Vec<ForwardTarget> = targets
        .iter()
        .filter(|t| at(t).is_some())
        .cloned()
        .collect();
    out.sort_by_key(|t| at(t) != Some(0));
    out
}

/// How far one target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardStatus {
    /// Its turn is still to come.
    Waiting,
    /// On its way.
    Sending,
    /// All of it is there.
    Sent,
    /// It failed with this outcome (`None`: the session is gone). With
    /// `copied` the message is there and only the text sent along is not.
    Failed {
        /// What the server or the connection said.
        outcome: Option<ActionOutcome>,
        /// The message itself arrived.
        copied: bool,
    },
}

#[derive(Debug, Clone)]
struct Entry {
    to: ChannelId,
    status: ForwardStatus,
    copied: bool,
    copy_id: Option<ClientMessageId>,
    note_id: Option<ClientMessageId>,
}

/// One message on its way to several targets, one after another. Every
/// target keeps its ids, so running a failed one again never posts twice.
#[derive(Clone)]
pub struct ForwardRun {
    message: MessageId,
    note: Arc<str>,
    entries: Vec<Entry>,
}

impl std::fmt::Debug for ForwardRun {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForwardRun")
            .field("message", &self.message)
            .field("entries", &self.entries)
            .finish_non_exhaustive()
    }
}

impl ForwardRun {
    /// `message` to `targets`, each followed by `note` unless it is blank.
    pub fn new(message: MessageId, targets: &[ChannelId], note: &str) -> Self {
        let entry = |to: &ChannelId| Entry {
            to: *to,
            status: ForwardStatus::Waiting,
            copied: false,
            copy_id: None,
            note_id: None,
        };
        Self {
            message,
            note: Arc::from(note.trim()),
            entries: targets
                .iter()
                .take(MAX_FORWARD_TARGETS)
                .map(entry)
                .collect(),
        }
    }

    /// Every target and how far it is.
    pub fn statuses(&self) -> impl Iterator<Item = (ChannelId, ForwardStatus)> + '_ {
        self.entries.iter().map(|e| (e.to, e.status))
    }

    /// Something is still to be sent or on its way.
    pub fn is_running(&self) -> bool {
        self.statuses()
            .any(|(_, s)| matches!(s, ForwardStatus::Waiting | ForwardStatus::Sending))
    }

    /// The targets that failed.
    pub fn failed(&self) -> usize {
        self.statuses()
            .filter(|(_, s)| matches!(s, ForwardStatus::Failed { .. }))
            .count()
    }

    fn current(&mut self) -> Option<&mut Entry> {
        let at = (self.entries.iter())
            .position(|e| e.status == ForwardStatus::Sending)
            .or_else(|| {
                self.entries
                    .iter()
                    .position(|e| e.status == ForwardStatus::Waiting)
            })?;
        self.entries.get_mut(at)
    }

    /// Whether the next step needs a new id; `None` when nothing is left.
    pub fn next_needs_id(&mut self) -> Option<bool> {
        let e = self.current()?;
        Some(if e.copied { e.note_id } else { e.copy_id }.is_none())
    }

    /// The next step, on its way from now. `fresh` is the id for it where
    /// [`Self::next_needs_id`] asked for one; without any id the target
    /// fails, and there is no step.
    pub fn step(&mut self, fresh: Option<ClientMessageId>) -> Option<ForwardAction> {
        let (message, note) = (self.message, Arc::clone(&self.note));
        let e = self.current()?;
        e.status = ForwardStatus::Sending;
        let kept = if e.copied {
            &mut e.note_id
        } else {
            &mut e.copy_id
        };
        let Some(id) = kept.or(fresh) else {
            self.answered(None);
            return None;
        };
        *kept = Some(id);
        Some(if e.copied {
            ForwardAction::Note {
                to: e.to,
                id,
                text: note.to_string(),
            }
        } else {
            ForwardAction::Copy {
                message,
                to: e.to,
                id,
            }
        })
    }

    /// How the step on its way ended.
    pub fn answered(&mut self, outcome: Option<ActionOutcome>) {
        let more = !self.note.is_empty();
        let sending = |e: &&mut Entry| e.status == ForwardStatus::Sending;
        let Some(e) = self.entries.iter_mut().find(sending) else {
            return;
        };
        if outcome != Some(ActionOutcome::Done) {
            e.status = ForwardStatus::Failed {
                outcome,
                copied: e.copied,
            };
        } else if e.copied || !more {
            e.status = ForwardStatus::Sent;
        } else {
            e.copied = true;
        }
    }

    /// The failed targets get another turn, from where they stopped.
    pub fn retry(&mut self) {
        for e in &mut self.entries {
            if matches!(e.status, ForwardStatus::Failed { .. }) {
                e.status = ForwardStatus::Waiting;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::tree::GroupKey;
    use crate::fixtures;
    use owncord_client::types::{ChannelRow, WsErrorCode};

    const DONE: Option<ActionOutcome> = Some(ActionOutcome::Done);

    fn ch(id: i64) -> ChannelId {
        ChannelId::new(id).unwrap()
    }

    fn id(n: u8) -> ClientMessageId {
        ClientMessageId::new(1_773_484_200_000, [n; 16]).unwrap()
    }

    #[test]
    fn only_places_that_take_the_message_are_offered() {
        let base = |id: i64, name: &str| ChannelRow {
            id: ch(id),
            name: name.into(),
            ..(*fixtures::channels()[0]).clone()
        };
        let rows = [
            base(1, "general"),
            ChannelRow {
                kind: ChannelKind::Voice,
                ..base(2, "lounge")
            },
            ChannelRow {
                can_send: Some(false),
                ..base(3, "rules")
            },
            ChannelRow {
                can_attach: Some(false),
                ..base(4, "text-only")
            },
            ChannelRow {
                nsfw: true,
                ..base(5, "closed")
            },
            ChannelRow {
                nsfw: true,
                nsfw_acknowledged: true,
                ..base(6, "opened")
            },
        ];
        let groups = [ChannelGroup {
            key: GroupKey::Uncategorized,
            name: Some("Main".into()),
            channels: rows.map(Arc::new).into(),
        }];
        let session = SessionId::new(1).unwrap();
        let offered = |labelled, files| {
            let source = ForwardSource { labelled, files };
            forward_targets(&groups, &[], &Blocks::new(), session, source)
                .iter()
                .map(|t| t.id.get())
                .collect::<Vec<_>>()
        };
        assert_eq!(offered(false, false), [1, 4, 6]);
        assert_eq!(offered(false, true), [1, 6]);
        assert_eq!(offered(true, false), [6], "labelled stays labelled");
    }

    #[test]
    fn a_search_puts_names_that_start_with_it_first() {
        let target = |id, name: &str| ForwardTarget {
            id: ch(id),
            name: name.into(),
            kind: TargetKind::Dm(false),
            category: None,
        };
        let all = [target(1, "Big Games"), target(2, "games"), target(3, "x")];
        let ids = |q: &str| -> Vec<i64> {
            let found = find_targets(&all, q);
            found.iter().map(|t| t.id.get()).collect()
        };
        assert_eq!(ids(" game"), [2, 1]);
        assert_eq!(ids(""), [1, 2, 3]);
    }

    /// Two targets with a text: the first gets its copy but not the text,
    /// the second is refused. A retry sends only what is missing, under the
    /// ids of the first time.
    #[test]
    fn a_retry_sends_only_what_is_missing_with_the_same_ids() {
        let message = MessageId::new(9).unwrap();
        let mut run = ForwardRun::new(message, &[ch(1), ch(2)], " look ");
        let copy = |to, n| ForwardAction::Copy {
            message,
            to: ch(to),
            id: id(n),
        };
        let note = |to, n| ForwardAction::Note {
            to: ch(to),
            id: id(n),
            text: "look".into(),
        };
        let refused = Some(ActionOutcome::Refused(Some(WsErrorCode::Forbidden)));
        assert_eq!(run.next_needs_id(), Some(true));
        assert_eq!(run.step(Some(id(1))), Some(copy(1, 1)));
        run.answered(DONE);
        assert_eq!(run.step(Some(id(2))), Some(note(1, 2)));
        run.answered(Some(ActionOutcome::Unconfirmed));
        assert_eq!(run.step(Some(id(3))), Some(copy(2, 3)));
        run.answered(refused);
        assert_eq!((run.next_needs_id(), run.failed()), (None, 2));
        assert!(!run.is_running());

        run.retry();
        assert_eq!(run.next_needs_id(), Some(false));
        assert_eq!(run.step(None), Some(note(1, 2)));
        run.answered(DONE);
        assert_eq!(run.step(None), Some(copy(2, 3)));
        run.answered(DONE);
        assert_eq!(run.step(Some(id(4))), Some(note(2, 4)));
        run.answered(DONE);
        assert!(run.statuses().all(|(_, s)| s == ForwardStatus::Sent));
    }

    #[test]
    fn without_an_id_the_target_fails_and_the_next_goes_on() {
        let mut run = ForwardRun::new(MessageId::new(9).unwrap(), &[ch(1), ch(2)], "");
        assert_eq!(run.step(None), None);
        assert_eq!(run.failed(), 1);
        assert!(run.step(Some(id(1))).is_some());
        run.answered(DONE);
        assert!(!run.is_running());
    }
}
