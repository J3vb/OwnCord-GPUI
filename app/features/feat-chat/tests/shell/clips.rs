//! The player row of an audio clip.

use owncord_client::clips::{AudioOut, AudioStream, ClipFetch, Fill};
use owncord_client::images::{BoxFuture, MediaReply, TransportError};
use owncord_services::clips::Clips;

use super::*;

/// No sound at all: this is about the row.
struct Silent;

impl ClipFetch for Silent {
    fn fetch_clip(
        &self,
        session: SessionId,
        _: String,
        _: u64,
    ) -> BoxFuture<'static, Result<MediaReply, TransportError>> {
        assert_eq!(session, super::session());
        Box::pin(async { Err(TransportError::Closed) })
    }
}

impl AudioStream for Silent {
    fn failed(&self) -> bool {
        false
    }
}

impl AudioOut for Silent {
    fn start(&self, _: Fill) -> Box<dyn AudioStream> {
        Box::new(Self)
    }
}

/// A press on the volume bar sets it, a drag along it follows the pointer,
/// its left end mutes, and the mute button brings the sound back.
#[gpui::test]
fn the_volume_bar_sets_how_loud_clips_play(cx: &mut TestAppContext) {
    use owncord_client::types::{Attachment, DeltaKind};

    cx.update(|cx| owncord_services::init_clips(Arc::new(Silent), Arc::new(Silent), cx));
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut row = (*fixtures::messages(fixtures::GENERAL, 13)[12]).clone();
    row.attachments = Arc::from(vec![Attachment {
        id: "a1".into(),
        filename: "take.ogg".into(),
        size: 5,
        mime_type: Some("audio/ogg".into()),
        url: None,
        width: None,
        height: None,
        duration_ms: None,
        waveform: None,
    }]);
    let appended = DeltaKind::MessagesAppended {
        window: WindowKey(ch(fixtures::GENERAL)),
        rows: vec![Arc::new(row)],
    };
    apply(&models, &mut vcx, 2, appended);

    let volume = |vcx: &mut VisualTestContext| vcx.update(|_, cx| Clips::volume(cx));
    let bar = bounds(&mut vcx, "clip-volume-12-0");
    let at = |part: f32| gpui::point(bar.left() + bar.size.width * part, bar.center().y);
    let (button, none) = (gpui::MouseButton::Left, gpui::Modifiers::default());
    vcx.simulate_mouse_down(at(0.5), button, none);
    assert!((volume(&mut vcx) - 0.5).abs() < 0.02);
    vcx.simulate_mouse_move(at(0.75), button, none);
    assert!((volume(&mut vcx) - 0.75).abs() < 0.02);
    vcx.simulate_mouse_move(at(0.), button, none);
    vcx.simulate_mouse_up(at(0.), button, none);
    assert_eq!(volume(&mut vcx), 0.);
    vcx.simulate_mouse_move(at(0.9), None, none);
    assert_eq!(volume(&mut vcx), 0., "not a drag");
    vcx.update(|_, cx| Clips::toggle_mute(cx));
    assert!((volume(&mut vcx) - 0.75).abs() < 0.02);
}
