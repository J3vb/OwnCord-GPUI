//! The sequence numbers of a connection: what was applied and whether a frame was missed.

/// Sequence state of a session (section 4.3, D-30): the applied watermark
/// of the current seq epoch.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SeqState {
    /// Seq epochs started (a full resync starts a new one).
    pub epoch: u64,
    /// The highest seq applied in this epoch.
    pub applied: u64,
    /// The last epoch's watermark, while the `ready` that replaces its
    /// state has not been read.
    unsettled: Option<u64>,
}

/// What to do with a sequenced frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeqVerdict {
    /// At or below the watermark: drop before decoding.
    Duplicate,
    /// New: apply, then call [`SeqState::applied`].
    Apply,
}

impl SeqState {
    /// `auth_ok` with `replay_source: "none"`: a new epoch, watermark 0.
    /// [`SeqState::last_seq`] keeps the old one until [`SeqState::settle`].
    pub fn new_epoch(&mut self) {
        self.unsettled.get_or_insert(self.applied);
        self.epoch = self.epoch.saturating_add(1);
        self.applied = 0;
    }

    /// The new epoch's `ready` was read.
    pub fn settle(&mut self) {
        self.unsettled = None;
    }

    /// The `auth.last_seq` of the next dial. Until a `ready` was read this
    /// is still the last epoch's: the server takes 0 for a client that
    /// starts afresh and ends the call its last connection held.
    pub fn last_seq(&self) -> u64 {
        self.unsettled.unwrap_or(self.applied)
    }

    /// Classifies `seq`.
    pub fn check(&self, seq: u64) -> SeqVerdict {
        if seq <= self.applied {
            SeqVerdict::Duplicate
        } else {
            SeqVerdict::Apply
        }
    }

    /// Records `seq` as applied (or consumed by a decode failure).
    pub fn applied(&mut self, seq: u64) {
        self.applied = self.applied.max(seq);
    }
}

/// Per-socket `cseq` check (section 4.5).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CseqTracker {
    last: Option<u64>,
}

impl CseqTracker {
    /// Checks the `cseq` of one sequenced frame; returns `true` for a gap
    /// (the first frame must be 1, each next last + 1). Frames without
    /// `cseq` are not checked.
    pub fn observe(&mut self, cseq: Option<u64>) -> bool {
        let Some(c) = cseq else {
            return false;
        };
        let expected = match self.last {
            None => Some(1),
            Some(l) => l.checked_add(1),
        };
        self.last = Some(c);
        expected != Some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cseq_starts_at_one_and_counts_gaps() {
        let mut t = CseqTracker::default();
        assert!(!t.observe(None));
        assert!(!t.observe(Some(1)));
        assert!(!t.observe(Some(2)));
        assert!(t.observe(Some(4)));
        assert!(!t.observe(Some(5)), "the count continues after a gap");
        let mut first = CseqTracker::default();
        assert!(first.observe(Some(2)), "the first frame must be 1");
        let mut max = CseqTracker {
            last: Some(u64::MAX),
        };
        assert!(max.observe(Some(0)), "overflow is a gap, not a wrap");
    }

    #[test]
    fn seq_epochs_and_watermark() {
        let mut s = SeqState::default();
        assert_eq!(s.check(1), SeqVerdict::Apply);
        s.applied(5);
        assert_eq!(s.check(5), SeqVerdict::Duplicate);
        assert_eq!(s.check(3), SeqVerdict::Duplicate);
        s.applied(4);
        assert_eq!(s.applied, 5);
        s.new_epoch();
        assert_eq!(s.applied, 0);
        assert_eq!(
            s.check(2),
            SeqVerdict::Apply,
            "a lower server seq is new in a new epoch"
        );
        s.applied(2);
        assert_eq!(s.last_seq(), 5, "no `ready` was read yet");
        s.new_epoch();
        assert_eq!(s.last_seq(), 5);
        s.settle();
        assert_eq!(s.last_seq(), 0);
    }
}
