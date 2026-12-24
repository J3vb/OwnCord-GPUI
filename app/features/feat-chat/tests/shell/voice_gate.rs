//! A voice channel that cannot be joined now says why.

use owncord_client::types::{AttemptId, ConnectionState};

use super::*;

fn state(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, state: &ConnectionState) {
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            if s.set_state(session(), state) {
                cx.notify();
            }
        });
    });
    vcx.run_until_parked();
}

/// While the connection is away, and during the user's timeout, a click on a
/// voice channel asks for nothing and says why.
#[gpui::test]
fn a_click_on_a_voice_channel_says_why_it_cannot_be_joined(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let waits = ConnectionState::Reconnecting {
        failures: 1,
        retry_at: std::time::Instant::now() + std::time::Duration::from_secs(30),
        why: None,
        can_retry_now: true,
    };
    state(&models, &mut vcx, &waits);
    click(&mut vcx, "channel-10");
    assert_eq!(toast_texts(&mut vcx), ["Reconnecting\u{2026}"]);
    state(&models, &mut vcx, &ConnectionState::ServerBusy);
    let up = ConnectionState::Connected {
        attempt: AttemptId(2),
        restart_at: None,
    };
    state(&models, &mut vcx, &up);

    let until = 4_102_444_800_000; // 2100-01-01 00:00 UTC
    posting(&models, &mut vcx, 2, (false, false), Some(until));
    click(&mut vcx, "channel-10");
    assert_eq!(
        toast_texts(&mut vcx).last().map(String::as_str),
        Some("You can't join voice until 2100-01-01 00:00.")
    );
    assert!(sent.voice.borrow().is_empty());

    // Over, and the server says so.
    posting(&models, &mut vcx, 3, (true, true), None);
    click(&mut vcx, "channel-10");
    assert_eq!(
        sent.voice.borrow().as_slice(),
        [VoiceAsk::Join(session(), ch(fixtures::LOUNGE))]
    );
}

/// A channel where the user may not write is one they can still join.
#[gpui::test]
fn no_right_to_write_keeps_nobody_from_joining(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    posting(&models, &mut vcx, 2, (true, false), None);
    click(&mut vcx, "channel-10");
    assert!(toast_texts(&mut vcx).is_empty());
    assert_eq!(sent.voice.borrow().len(), 1);
}
