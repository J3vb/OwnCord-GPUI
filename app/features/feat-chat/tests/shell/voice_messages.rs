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
        session: SessionId,
        _: String,
        _: u64,
    ) -> BoxFuture<'static, Result<MediaReply, TransportError>> {
        assert_eq!(session, super::session());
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

/// A voice message (`v1`) and a video as the last message; counts what is
/// fetched.
fn with_voice(
    cx: &mut TestAppContext,
) -> (
    Entity<ServerShell>,
    Entity<ViewModels>,
    Arc<AtomicUsize>,
    VisualTestContext,
) {
    let fetches = Arc::new(AtomicUsize::new(0));
    let fetch = Arc::new(Fetches(Arc::clone(&fetches)));
    // The fetch runs on the runtime's threads.
    cx.executor().allow_parking();
    cx.update(|cx| {
        let runtime = owncord_bridge::RuntimeSlot::build().unwrap();
        owncord_bridge::Tokio::init(cx, runtime);
        owncord_services::init_clips(fetch, Arc::new(NoSound), cx);
    });
    let (shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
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
    (shell, models, fetches, vcx)
}

fn voice(vcx: &mut VisualTestContext) -> VoiceView {
    vcx.update(|_, cx| Clips::voice(session(), "v1", cx))
}

/// The card draws from what the message says; a press on the bars and the
/// speed work before anything is downloaded.
#[gpui::test]
fn a_voice_message_draws_and_moves_before_it_is_downloaded(cx: &mut TestAppContext) {
    let (_shell, _models, fetches, mut vcx) = with_voice(cx);
    assert!(vcx.debug_bounds("voice-message-11-0").is_some());
    assert!(
        vcx.debug_bounds("video-poster-11-1").is_some(),
        "no waveform"
    );

    let wave = bounds(&mut vcx, "voice-wave-11-0");
    let at = |part: f32| point(wave.left() + wave.size.width * part, wave.center().y);
    vcx.simulate_mouse_down(at(0.25), gpui::MouseButton::Left, Default::default());
    assert!((voice(&mut vcx).at - 0.25).abs() < 0.01);
    // The pointer slips off the bars and is followed on.
    let below = at(0.75) + point(px(0.), wave.size.height * 2.);
    vcx.simulate_mouse_move(below, gpui::MouseButton::Left, Default::default());
    vcx.simulate_mouse_up(below, gpui::MouseButton::Left, Default::default());
    click(&mut vcx, "voice-speed-11-0");
    let VoiceView { state, at, speed } = voice(&mut vcx);
    assert!(matches!(state, ClipView::Idle));
    assert!((at - 0.75).abs() < 0.01, "a drag moves on");
    assert_eq!(speed, Speed::Faster);
    assert_eq!(fetches.load(Ordering::SeqCst), 0);
}

/// Edge case: a drag that began on a text crosses the bars, with the button
/// still down. The message stays where it was.
#[gpui::test]
fn a_drag_from_elsewhere_moves_no_voice_message(cx: &mut TestAppContext) {
    let (_shell, _models, _fetches, mut vcx) = with_voice(cx);
    let wave = bounds(&mut vcx, "voice-wave-11-0");
    let above = wave.center() - point(px(0.), wave.size.height * 3.);
    let left = gpui::MouseButton::Left;
    vcx.simulate_mouse_down(above, left, Default::default());
    vcx.simulate_mouse_move(wave.center(), left, Default::default());
    vcx.simulate_mouse_up(wave.center(), left, Default::default());
    assert_eq!(voice(&mut vcx).at, 0.);
}

/// Edge case: the conversation is left, or the message deleted, while its
/// voice message plays or still loads. Nothing on screen could stop it, so it
/// ends.
#[gpui::test]
fn a_voice_message_ends_with_its_conversation_and_its_message(cx: &mut TestAppContext) {
    let (shell, models, _fetches, mut vcx) = with_voice(cx);
    let loads = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        matches!(voice(vcx).state, ClipView::Loading(_))
    };
    let go = |vcx: &mut VisualTestContext, to: i64| {
        vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(to), cx)));
        vcx.run_until_parked();
    };
    click(&mut vcx, "voice-play-11-0");
    assert!(loads(&mut vcx));
    go(&mut vcx, 2);
    assert!(!loads(&mut vcx));

    go(&mut vcx, fixtures::GENERAL);
    click(&mut vcx, "voice-play-11-0");
    let rows = fixtures::messages(fixtures::GENERAL, 12);
    let window = WindowKey(ch(fixtures::GENERAL));
    let remove = |vcx: &mut VisualTestContext, rev, n: usize| {
        let key = rows[n].key;
        apply(&models, vcx, rev, DeltaKind::MessageRemoved { window, key });
    };
    remove(&mut vcx, 11, 3);
    assert!(loads(&mut vcx), "another message");
    remove(&mut vcx, 12, 11);
    assert!(!loads(&mut vcx));
}
