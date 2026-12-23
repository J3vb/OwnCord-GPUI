//! What tells an open Moderation Center to read again.
//!
//! `mod_queue` says only that a report or an appeal changed, so the session
//! keeps two counters and nothing of the queues: no report, name or message
//! outlives the screen that shows it.

use owncord_proto::payloads::ModQueue;

use crate::delta::DeltaKind;

/// How often each queue may have changed in this session. A frame missed
/// while the connection was away counts too: every connection moves both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QueueChanges {
    /// The report queue.
    pub reports: u64,
    /// The appeal queue.
    pub appeals: u64,
}

impl QueueChanges {
    /// `mod_queue`: one of the queues changed.
    pub fn apply(&mut self, frame: &ModQueue) -> Vec<DeltaKind> {
        let before = *self;
        self.reports += u64::from(frame.report_id.is_some());
        self.appeals += u64::from(frame.appeal_id.is_some());
        if *self == before {
            return Vec::new();
        }
        vec![DeltaKind::ModerationQueuesChanged { changes: *self }]
    }

    /// A connection is up again: a change may have been missed.
    pub fn connected(&mut self) -> Vec<DeltaKind> {
        self.reports += 1;
        self.appeals += 1;
        vec![DeltaKind::ModerationQueuesChanged { changes: *self }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_moves_its_own_queue_and_a_connection_both() {
        let frame = |json: &str| serde_json::from_str::<ModQueue>(json).unwrap();
        let mut q = QueueChanges::default();
        assert_eq!(
            q.apply(&frame(r#"{"report_id":"a","state":"open"}"#)).len(),
            1
        );
        assert_eq!((q.reports, q.appeals), (1, 0));
        q.apply(&frame(r#"{"appeal_id":"b","state":"upheld"}"#));
        assert_eq!((q.reports, q.appeals), (1, 1));
        assert!(q.apply(&frame(r#"{"state":"open"}"#)).is_empty());
        q.connected();
        assert_eq!((q.reports, q.appeals), (2, 2));
    }
}
