//! What each frame does to the counters of the moderation queues.

use crate::delta::DeltaKind;
use crate::rows::ModerationChanges;
use owncord_proto::payloads::{JoinAlarm, ModQueue};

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
