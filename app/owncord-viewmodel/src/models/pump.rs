//! The event pump into the view models, and the client's delta accumulator as
//! the pump's source.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Entity, Task, WeakEntity};
use owncord_bridge::{EventPump, PumpBudget, PumpSource, Wake};
use owncord_client::types::{DeltaGroup, SharedAccumulator};

use super::ViewModels;

/// [`SharedAccumulator`] seen through the bridge's [`PumpSource`] (a
/// newtype: both the trait and the type come from other crates).
#[derive(Debug, Clone)]
struct AccumulatorSource(Arc<SharedAccumulator>);

impl PumpSource for AccumulatorSource {
    type Group = DeltaGroup;

    fn take_all(&self) -> VecDeque<DeltaGroup> {
        self.0.take_all()
    }

    fn weight(group: &DeltaGroup) -> usize {
        group.len()
    }
}

/// Starts the event pump: waits for wakes from the client's accumulator and
/// applies whole groups to `models` in budgeted turns (section 3.2). The
/// returned task owns the loop; dropping it stops the pump.
///
/// `after_turn` runs in the same `cx.update`, right after a turn's groups
/// were applied, so what it reads from the view models already holds that
/// turn's deltas. A turn that spent its budget with groups left over skips
/// it: the next one follows at once, and until then the view models are
/// behind what the client said. It also runs on a turn that applied nothing
/// (a wake from another source sharing the same [`Wake`]).
pub fn start_pump(
    models: &Entity<ViewModels>,
    deltas: Arc<SharedAccumulator>,
    wake: Arc<Wake>,
    mut after_turn: impl FnMut(&mut App) + 'static,
    cx: &mut App,
) -> Task<()> {
    let weak: WeakEntity<ViewModels> = models.downgrade();
    let pump = EventPump::new(
        Arc::new(AccumulatorSource(deltas)),
        wake,
        PumpBudget::default(),
    );
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        pump.run(
            |p| {
                let Some(models) = weak.upgrade() else {
                    return false;
                };
                cx.update(|cx| {
                    let done = models.update(cx, |m, cx| {
                        p.turn(|g| {
                            m.apply_group(g, cx);
                        })
                    });
                    if done.pending == 0 {
                        after_turn(cx);
                    }
                });
                true
            },
            move |d: Duration| executor.timer(d),
        )
        .await;
    })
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
