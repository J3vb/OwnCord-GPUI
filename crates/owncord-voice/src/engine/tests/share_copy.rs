//! The small copy beside a shared screen.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::ScreenShare;

use super::share_screen::{SHARE, asked, share, told};
use super::*;

/// What went out of the shared screen: a new publication or a change of it,
/// its copies and its rate.
fn screen(script: &Script) -> Vec<(bool, Copies, u64)> {
    let of = |l| match l {
        Log::PublishVideo { spec, .. } if spec.screen.is_some() => Some((true, spec)),
        Log::ChangeVideo { spec, .. } if spec.screen.is_some() => Some((false, spec)),
        _ => None,
    };
    let sent = asked(script).into_iter().filter_map(of);
    sent.map(|(new, s)| (new, s.copies, s.bitrate)).collect()
}

/// Beside the camera the limit has no room for the copy. Viewers keep the
/// picture all the same, and only the rates change; the user's own switch
/// still takes the copy away.
#[tokio::test(start_paused = true)]
async fn the_copy_of_a_share_stays_while_the_camera_goes_on_and_off() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.submit(VoiceDirective::SetVideoRules {
        owner: a,
        rules: capped_at(2_500_000),
    });
    let copy = ScreenShare {
        copy: true,
        ..SHARE
    };
    share(&h, a, Some(copy));
    h.settle().await;
    h.screens.picture(1920, 1080);
    let started = ["ScreenShare(Starting)", "ScreenShare(On)"];
    assert_eq!(told(&mut h, a).await, started);
    for on in [true, false] {
        h.submit(VoiceDirective::SetCamera { owner: a, on });
        h.settle().await;
        tokio::time::advance(Duration::from_secs(1)).await;
        h.settle().await;
    }
    // A window can be too small for a copy.
    h.screens.picture(400, 300);
    h.settle().await;
    let on = |new, rate| (new, Copies::On, rate);
    let mut want = vec![on(true, 2_500_000), (false, Copies::Kept, 1_875_000)];
    want.extend([on(false, 2_500_000); 2]);
    assert_eq!(screen(&h.script), want);
    assert_eq!(told(&mut h, a).await, [""; 0], "it stayed on");

    share(&h, a, Some(SHARE));
    h.settle().await;
    tokio::time::advance(Duration::from_secs(1)).await;
    h.settle().await;
    let last = screen(&h.script).pop();
    assert_eq!(last, Some((true, Copies::Off, 2_500_000)));
    h.engine.close().await;
}
