//! What the start keeps running.

use owncord_viewmodel::TimeZone;

use owncord_client::types::{DeltaSink as _, SessionId, SharedAccumulator, WindowKey};
use owncord_viewmodel::fixtures;

use super::*;

/// The pump the app starts, kept only by `AppTasks`, applies a group
/// pushed after the code that started it returned.
#[gpui::test]
fn the_pump_kept_for_the_app_lifetime_delivers_deltas(cx: &mut gpui::TestAppContext) {
    let wake = Arc::new(Wake::new());
    let w = Arc::clone(&wake);
    let deltas = Arc::new(SharedAccumulator::new(move || w.wake()));
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        let pump = start_pump(&m, Arc::clone(&deltas), wake, |_| {}, cx);
        keep_for_app_lifetime(vec![pump], Vec::new(), cx);
        m
    });
    cx.run_until_parked();
    let session = SessionId::new(1).unwrap();
    deltas.push(fixtures::ready(session, 5));
    cx.run_until_parked();
    cx.update(|cx| {
        let general = WindowKey(owncord_client::types::ChannelId::new(fixtures::GENERAL).unwrap());
        let window = models.update(cx, |m, cx| m.window(general, cx));
        assert_eq!(window.read(cx).len(), 5);
        assert_eq!(
            models.read(cx).shown_tree().read(cx).text_channels().len(),
            4
        );
    });
}
