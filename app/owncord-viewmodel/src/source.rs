//! The client's delta accumulator as the bridge pump's source.

use std::collections::VecDeque;
use std::sync::Arc;

use owncord_bridge::PumpSource;
use owncord_client::types::{DeltaGroup, SharedAccumulator};

/// [`SharedAccumulator`] seen through the bridge's [`PumpSource`] (a
/// newtype: both the trait and the type come from other crates).
#[derive(Debug, Clone)]
pub struct AccumulatorSource(pub Arc<SharedAccumulator>);

impl PumpSource for AccumulatorSource {
    type Group = DeltaGroup;

    fn take_all(&self) -> VecDeque<DeltaGroup> {
        self.0.take_all()
    }

    fn weight(group: &DeltaGroup) -> usize {
        group.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::{ChannelId, DeltaKind, DeltaSink as _, Rev, SessionId};

    #[test]
    fn takes_groups_in_order_and_weighs_by_deltas() {
        let acc = Arc::new(SharedAccumulator::new(|| {}));
        let s = SessionId::new(1).unwrap();
        let c = ChannelId::new(1).unwrap();
        acc.push(DeltaGroup::new(
            s,
            Rev(1),
            vec![DeltaKind::ChannelRemoved { channel: c }],
        ));
        acc.push(DeltaGroup::new(
            s,
            Rev(2),
            vec![
                DeltaKind::TypingChanged {
                    channel: c,
                    users: Arc::from([]),
                },
                DeltaKind::SessionEnded,
            ],
        ));
        let src = AccumulatorSource(acc);
        let groups = src.take_all();
        assert_eq!(
            groups.len(),
            1,
            "SessionEnded swallows the session's groups"
        );
        assert_eq!(AccumulatorSource::weight(&groups[0]), 1);
        assert!(src.take_all().is_empty());
    }
}
