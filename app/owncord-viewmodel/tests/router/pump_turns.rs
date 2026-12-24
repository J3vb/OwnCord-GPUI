//! A burst too large for one turn of the pump.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AppContext as _, TestAppContext};
use owncord_bridge::{PumpBudget, Wake};
use owncord_client::types::{DeltaGroup, DeltaKind, DeltaSink as _, Rev, SharedAccumulator};
use owncord_viewmodel::{TimeZone, ViewModels, start_pump};

use super::{ch, dm, sid, unread};

/// `after_turn` waits until the groups left over by a turn are applied: what
/// is judged there (an alert for a DM that just opened) needs the last one.
#[gpui::test]
fn after_turn_waits_for_the_groups_left_over(cx: &mut TestAppContext) {
    let wake = Arc::new(Wake::new());
    let w = Arc::clone(&wake);
    let acc = Arc::new(SharedAccumulator::new(move || w.wake()));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let seen: Rc<RefCell<Vec<bool>>> = Rc::default();
    let (log, watched) = (Rc::clone(&seen), models.clone());
    let after = move |cx: &mut gpui::App| {
        let direct = watched.read(cx).direct.read(cx);
        log.borrow_mut().push(direct.is_dm(sid(1), ch(40)));
    };
    let _pump = cx.update(|cx| start_pump(&models, Arc::clone(&acc), wake, after, cx));
    // The first group alone spends a whole turn.
    let whole = i64::try_from(PumpBudget::default().deltas).unwrap();
    let burst = (1..=whole).map(|n| unread(1_000 + n, 1)).collect();
    acc.push(DeltaGroup::new(sid(1), Rev(1), burst));
    let opened = DeltaKind::DmsChanged {
        dms: Arc::new([dm(40)]),
    };
    acc.push(DeltaGroup::new(sid(1), Rev(2), vec![opened]));
    cx.run_until_parked();
    cx.executor().advance_clock(PumpBudget::default().floor);
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), vec![true]);
}
