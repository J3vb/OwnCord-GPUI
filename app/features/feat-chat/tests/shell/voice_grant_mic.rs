//! The voice panel while no microphone works.

use std::time::{Duration, Instant};

use owncord_client::types::CallStatus;

use super::*;

fn without_microphone(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, without: bool) {
    let call = models.read_with(vcx, |m, cx| m.voice.read(cx).status().clone());
    let CallStatus::Held {
        owner,
        mut media,
        moved,
    } = call
    else {
        panic!("not in a call");
    };
    media.no_microphone = without;
    let status = CallStatus::Held {
        owner,
        media,
        moved,
    };
    vcx.update(|_, cx| models.update(cx, |m, cx| m.set_call_status(status, Instant::now(), cx)));
    vcx.run_until_parked();
}

/// The button asks once and waits; one that works takes the row away, and the
/// next failure starts afresh.
#[gpui::test]
fn a_call_without_a_microphone_offers_to_try_again(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let vcx = &mut vcx;
    vcx.update(|_, cx| fixtures::call(&models, session(), Duration::from_secs(5), cx));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("voice-no-mic").is_none());
    without_microphone(&models, vcx, true);
    let asked = |sent: &Sent| sent.voice.borrow().len();
    let first = bounds(vcx, "voice-no-mic");
    click(vcx, "voice-grant-mic");
    assert_eq!(sent.voice.borrow().as_slice(), [VoiceAsk::Microphone]);
    click(vcx, "voice-grant-mic");
    assert_eq!(asked(&sent), 1, "it is being tried");
    vcx.executor().advance_clock(Duration::from_secs(5));
    vcx.run_until_parked();
    let still = bounds(vcx, "voice-no-mic");
    assert!(still.size.height > px(0.) && first.size.width == still.size.width);
    click(vcx, "voice-grant-mic");
    assert_eq!(asked(&sent), 2);
    without_microphone(&models, vcx, false);
    assert!(vcx.debug_bounds("voice-no-mic").is_none());
    without_microphone(&models, vcx, true);
    click(vcx, "voice-grant-mic");
    assert_eq!(asked(&sent), 3, "the try from before is over");
}
