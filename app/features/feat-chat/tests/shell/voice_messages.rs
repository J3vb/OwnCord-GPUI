//! A voice message in the chat (UI-102).

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use owncord_client::clips::{AudioOut, AudioStream, ClipFetch, Fill, Speed};
use owncord_client::images::{BoxFuture, MediaReply, TransportError};
use owncord_client::types::{DeltaKind, WindowKey};
use owncord_services::clips::{ClipView, Clips, VoiceView};

/// Counts the fetches, and never answers one.
struct Fetches(Arc<AtomicUsize>);

impl ClipFetch for Fetches {
    fn fetch_clip(
        &self,
        _: SessionId,
        _: String,
        _: u64,
    ) -> BoxFuture<'static, Result<MediaReply, TransportError>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::pending())
    }
}

struct NoSound;

impl AudioStream for NoSound {
    fn failed(&self) -> bool {
        false
    }
}

impl AudioOut for NoSound {
    fn start(&self, _: Fill) -> Box<dyn AudioStream> {
        Box::new(Self)
    }
}

/// The card draws from what the message says; a press on the bars and the
/// speed work before anything is downloaded.
#[gpui::test]
fn a_voice_message_draws_and_moves_before_it_is_downloaded(cx: &mut TestAppContext) {
    let (_shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    let fetches = Arc::new(AtomicUsize::new(0));
    let fetch = Arc::new(Fetches(Arc::clone(&fetches)));
    vcx.update(|_, cx| owncord_services::init_clips(fetch, Arc::new(NoSound), cx));
    let mut file = picture("v1");
    file.filename = "voice-message.webm".into();
    // What a server finds in the bytes of a WebM file with sound only.
    file.mime_type = Some("video/webm".into());
    file.duration_ms = Some(15_000);
    let mut plain = file.clone();
    plain.id = "v2".into();
    file.waveform = Some("AP8g_xA".into());
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
    row.attachments = Arc::from([file, plain]);
    let window = WindowKey(ch(fixtures::GENERAL));
    let row = Arc::new(row);
    apply(
        &models,
        &mut vcx,
        10,
        DeltaKind::MessageReplaced { window, row },
    );
    assert!(vcx.debug_bounds("voice-message-11-0").is_some());
    assert!(
        vcx.debug_bounds("video-poster-11-1").is_some(),
        "no waveform"
    );

    let voice = |vcx: &mut VisualTestContext| vcx.update(|_, cx| Clips::voice(session(), "v1", cx));
    let wave = bounds(&mut vcx, "voice-wave-11-0");
    let at = |part: f32| point(wave.left() + wave.size.width * part, wave.center().y);
    vcx.simulate_mouse_down(at(0.25), gpui::MouseButton::Left, Default::default());
    assert!((voice(&mut vcx).at - 0.25).abs() < 0.01);
    vcx.simulate_mouse_move(at(0.75), gpui::MouseButton::Left, Default::default());
    vcx.simulate_mouse_up(at(0.75), gpui::MouseButton::Left, Default::default());
    click(&mut vcx, "voice-speed-11-0");
    let VoiceView { state, at, speed } = voice(&mut vcx);
    assert!(matches!(state, ClipView::Idle));
    assert!((at - 0.75).abs() < 0.01, "a drag moves on");
    assert_eq!(speed, Speed::Faster);
    assert_eq!(fetches.load(Ordering::SeqCst), 0);
}
