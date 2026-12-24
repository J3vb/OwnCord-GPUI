//! What the media server takes from the user, as the call is told.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;

/// The joined room's rights count, and later ones; the same again says
/// nothing, and neither does a change of the microphone alone.
#[tokio::test(start_paused = true)]
async fn the_rights_are_told_when_they_change() {
    let mut h = Harness::new();
    let a = owner(1);
    h.script.screen_refused.store(true, Ordering::SeqCst);
    h.start(a, KeyRole::Holder);
    let told = async |h: &mut Harness| {
        let mut out = h.outputs(a).await;
        out.retain(|o| o.starts_with("ShareRights"));
        out
    };
    let says = |camera, screen, sound| {
        let rights = ShareRights {
            camera,
            screen,
            sound,
        };
        format!("{:?}", VoiceOutputKind::ShareRights(rights))
    };
    assert_eq!(told(&mut h).await, [says(true, false, true)]);
    let none = Rights {
        microphone: false,
        camera: false,
        screen: false,
        shared_sound: false,
    };
    for (rights, want) in [
        (none, vec![says(false, false, false)]),
        (none, vec![]),
        (Rights::ALL, vec![says(true, true, true)]),
        (
            Rights {
                microphone: false,
                ..Rights::ALL
            },
            vec![],
        ),
    ] {
        h.script.signal(1, RoomSignal::Rights(rights)).await;
        assert_eq!(told(&mut h).await, want);
    }
    h.engine.close().await;
}
