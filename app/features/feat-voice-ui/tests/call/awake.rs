//! The display stays on while pictures of the call show.

use gpui::WindowVisibility;
use owncord_client::types::{ScreenShareState, SoundShareState};

use super::*;

/// The display of a fake computer: how often it is kept on now.
#[derive(Default, Clone)]
pub(super) struct Display(Rc<Cell<usize>>);

struct Hold(Rc<Cell<usize>>);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

impl Display {
    pub(super) fn keep_on(&self, cx: &mut App) -> Task<()> {
        self.0.set(self.0.get() + 1);
        let hold = Hold(Rc::clone(&self.0));
        cx.spawn(async move |_| {
            let _hold = hold;
            std::future::pending::<()>().await;
        })
    }
}

impl Call {
    /// Whether the display is kept on some seconds later; the pictures go on.
    fn display_stays_on(&mut self) -> bool {
        for _ in 0..12 {
            self.frames(1);
            self.pass(Duration::from_millis(500));
        }
        let holds = self.display.0.get();
        assert!(holds <= 1, "{holds} at once");
        holds == 1
    }
}

#[gpui::test]
fn pictures_of_the_call_keep_the_display_on(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    assert!(c.display_stays_on(), "cameras of others");
    c.vcx.simulate_visibility_change(WindowVisibility::Hidden);
    assert!(!c.display_stays_on(), "nobody sees them");
    c.vcx.simulate_visibility_change(WindowVisibility::Visible);
    assert!(c.display_stays_on());

    // The last camera goes off.
    c.vcx.update(|_, cx| {
        fixtures::lounge(&c.models, session(), 5, &[], &[], cx);
    });
    assert!(!c.display_stays_on(), "nobody sends pictures");
    c.vcx.update(|_, cx| {
        fixtures::lounge(&c.models, session(), 5, &[2], &[], cx);
    });
    assert!(c.display_stays_on());
    c.vcx.update(|_, cx| {
        c.models.update(cx, |m, cx| {
            m.set_call_status(CallStatus::Idle, std::time::Instant::now(), cx);
        });
    });
    assert!(!c.display_stays_on(), "the call ended");
}

/// A shared screen sends nothing while nothing moves on it, and somebody
/// still reads it.
#[gpui::test]
fn a_still_picture_keeps_it_on_too(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    assert!(c.display_stays_on());
    c.pass(Duration::from_secs(600));
    assert_eq!(c.display.0.get(), 1);
}

#[gpui::test]
fn the_users_own_share_counts_and_the_look_at_the_camera_does_not(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.pictures.add_preview(HD, 10);
    c.vcx.update(|_, cx| {
        fixtures::lounge(&c.models, session(), 5, &[], &[], cx);
    });
    c.click("call-camera");
    c.frames(3);
    assert!(c.shown("camera-preview"));
    assert!(!c.display_stays_on());

    c.vcx.update(|_, cx| {
        fixtures::lounge(&c.models, session(), 5, &[], &[1], cx);
    });
    c.pictures.add(session(), screen(1), HD, 80);
    c.sharing(ScreenShareState::On, SoundShareState::Off);
    assert!(c.display_stays_on());
}
