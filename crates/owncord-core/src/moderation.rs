//! What tells the moderation screens to read again.
//!
//! `mod_queue` says only that a report or an appeal changed; `mod_action`
//! and `appeal_status` are about the user's own account. The session keeps
//! counters and nothing of what changed: no report, name or reason outlives
//! the screen that shows it. A `join_alarm` is kept whole: it is two numbers,
//! and the server does not tell it again.

use owncord_proto::payloads::{JoinAlarm, ModQueue};

use crate::delta::DeltaKind;

/// How often each part may have changed in this session. A frame missed
/// while the connection was away counts too: every connection moves all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModerationChanges {
    /// The report queue.
    pub reports: u64,
    /// The appeal queue.
    pub appeals: u64,
    /// What moderators did to the user's account, and the user's appeals.
    pub own: u64,
    /// The alarms so far: a second one may carry the same numbers.
    pub alarms: u64,
    /// The last alarm about many new accounts.
    pub alarm: Option<JoinAlarm>,
}

impl ModerationChanges {
    /// `mod_queue`: one of the queues changed.
    pub fn apply(&mut self, frame: &ModQueue) -> Vec<DeltaKind> {
        let before = *self;
        self.reports += u64::from(frame.report_id.is_some());
        self.appeals += u64::from(frame.appeal_id.is_some());
        if *self == before {
            return Vec::new();
        }
        vec![DeltaKind::ModerationChanged { changes: *self }]
    }

    /// `mod_action` or `appeal_status`: the user's own standing changed.
    pub fn own_changed(&mut self) -> Vec<DeltaKind> {
        self.own += 1;
        vec![DeltaKind::ModerationChanged { changes: *self }]
    }

    /// `join_alarm`: many new accounts joined.
    pub fn alarmed(&mut self, alarm: JoinAlarm) -> Vec<DeltaKind> {
        self.alarms += 1;
        self.alarm = Some(alarm);
        vec![DeltaKind::ModerationChanged { changes: *self }]
    }

    /// A connection is up again: a change may have been missed.
    pub fn connected(&mut self) -> Vec<DeltaKind> {
        self.own += 1;
        self.reports += 1;
        self.appeals += 1;
        vec![DeltaKind::ModerationChanged { changes: *self }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_moves_its_own_part_and_a_connection_all() {
        let frame = |json: &str| serde_json::from_str::<ModQueue>(json).unwrap();
        let mut q = ModerationChanges::default();
        assert_eq!(
            q.apply(&frame(r#"{"report_id":"a","state":"open"}"#)).len(),
            1
        );
        assert_eq!((q.reports, q.appeals), (1, 0));
        q.apply(&frame(r#"{"appeal_id":"b","state":"upheld"}"#));
        assert_eq!((q.reports, q.appeals), (1, 1));
        assert!(q.apply(&frame(r#"{"state":"open"}"#)).is_empty());
        q.own_changed();
        assert_eq!((q.reports, q.appeals, q.own), (1, 1, 1));
        q.connected();
        assert_eq!((q.reports, q.appeals, q.own), (2, 2, 2));
        assert_eq!((q.alarms, q.alarm), (0, None));
        let alarm = JoinAlarm {
            count: 12,
            minutes: 5,
            lockdown: false,
        };
        q.alarmed(alarm);
        assert_eq!(q.alarmed(alarm).len(), 1, "the same numbers alarm again");
        q.connected();
        assert_eq!((q.alarms, q.alarm), (2, Some(alarm)));
    }
}
