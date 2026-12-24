//! What goes out of a shared screen, in the card (UI-183).

use owncord_client::types::{SoundShareState, StreamInfo, StreamLimit};

use super::*;

impl Call {
    /// The user shares the first screen, and others get it.
    fn on_air(cx: &mut TestAppContext) -> Self {
        let mut c = Self::open(cx, CameraState::Off, size(px(1200.), px(800.)));
        c.click("call-screen");
        c.vcx.simulate_keystrokes("enter");
        c.sharing(ScreenShareState::On, SoundShareState::Off);
        c
    }

    /// The user's own screen: the only one the engine may be asked to read.
    fn own_screen(&mut self) -> VideoSource {
        self.vcx.update(|_, cx| {
            let grid = self.models.read(cx).call_grid.read(cx);
            let user = grid.people().iter().find(|p| p.me).unwrap().user;
            VideoSource {
                user,
                kind: VideoKind::Screen,
            }
        })
    }

    fn reads_own(&mut self) -> bool {
        self.frames(1);
        let own = self.own_screen();
        let wanted = self.pictures.stage().infos_wanted(session());
        assert!(wanted.iter().all(|w| *w == own));
        !wanted.is_empty()
    }

    fn goes_out(&mut self, limit: Option<StreamLimit>) {
        let info = StreamInfo {
            size: Some(HD),
            fps: Some(60),
            bps: Some(5_800_000),
            limit,
            ..StreamInfo::default()
        };
        let own = self.own_screen();
        self.pictures.stage().tell_info(session(), own, info);
        self.vcx.run_until_parked();
    }
}

#[gpui::test]
fn the_card_says_what_goes_out_and_what_holds_it_back(cx: &mut TestAppContext) {
    let mut c = Call::on_air(cx);
    assert!(!c.reads_own(), "nobody looks");

    c.click("call-screen");
    assert!(c.reads_own());
    // Nothing is known yet, and the card does not grow when it is.
    assert!(!c.shown("share-sending") && !c.shown("share-sending-less"));
    let height = c.vcx.debug_bounds("share-card").unwrap().size.height;
    c.goes_out(None);
    assert!(c.shown("share-sending") && !c.shown("share-sending-less"));
    assert_eq!(
        c.vcx.debug_bounds("share-card").unwrap().size.height,
        height
    );
    c.goes_out(Some(StreamLimit::Upload));
    assert!(c.shown("share-sending-less") && !c.shown("share-sending"));
    c.goes_out(Some(StreamLimit::Unwatched));
    assert!(c.shown("share-sending"));

    c.click("call-screen");
    assert!(!c.shown("share-card") && !c.reads_own());
}

/// Edge case: the numbers of the last share do not stand over the next one.
#[gpui::test]
fn a_share_that_starts_says_nothing_yet(cx: &mut TestAppContext) {
    let mut c = Call::on_air(cx);
    c.click("call-screen");
    assert!(c.reads_own());
    c.goes_out(None);
    c.sharing(ScreenShareState::Starting, SoundShareState::Off);
    assert!(!c.shown("share-sending") && !c.reads_own());
    c.sharing(ScreenShareState::On, SoundShareState::Off);
    assert!(c.shown("share-card") && c.reads_own() && !c.shown("share-sending"));
}
