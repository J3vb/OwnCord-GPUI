//! The camera while the app is in the background, on a phone.

use feat_voice_ui::CameraAway;
use gpui::AppLifecyclePhase::{self, Active, Background, Foreground, Inactive};

use super::*;

struct Phone {
    call: Call,
    away: Entity<CameraAway>,
}

impl Phone {
    fn new(cx: &mut TestAppContext, own: CameraState) -> Self {
        let mut call = Call::open(cx, own, size(px(1200.), px(800.)));
        let (models, actions) = (call.models.clone(), Rc::clone(&call.actions));
        let away = (call.vcx).update(|_, cx| cx.new(|cx| CameraAway::new(&models, actions, cx)));
        call.asked();
        Self { call, away }
    }

    /// The app goes through `phases`; what it asks for then.
    fn goes(&mut self, phases: &[AppLifecyclePhase]) -> Vec<Asked> {
        for phase in phases {
            (self.call.vcx).update(|_, cx| self.away.update(cx, |a, cx| a.phase(*phase, cx)));
            self.call.vcx.run_until_parked();
        }
        self.call.asked()
    }

    /// The engine says this of the camera.
    fn own(&mut self, own: CameraState) {
        self.call.own_camera(own);
    }

    /// The engine turned the camera off.
    fn is_off(&mut self) {
        self.call.hold(fixtures::LOUNGE, 1);
        assert_eq!(self.call.asked(), []);
    }
}

#[gpui::test]
fn the_camera_goes_off_in_the_background_and_comes_back(cx: &mut TestAppContext) {
    let mut p = Phone::new(cx, CameraState::On);
    assert_eq!(p.goes(&[Inactive, Active]), [], "a question of the system");
    assert_eq!(p.goes(&[Inactive, Background]), [Asked::Camera(false)]);
    p.is_off();
    assert_eq!(p.goes(&[Foreground, Active]), [Asked::Camera(true)]);
    assert_eq!(p.goes(&[Inactive, Active]), [], "once");
}

/// The user is back before the engine said that the camera is off.
#[gpui::test]
fn a_very_short_time_away_leaves_the_camera_on(cx: &mut TestAppContext) {
    let mut p = Phone::new(cx, CameraState::On);
    let asked = p.goes(&[Inactive, Background, Foreground, Active]);
    assert_eq!(asked, [Asked::Camera(false), Asked::Camera(true)]);
}

#[gpui::test]
fn a_camera_that_was_off_stays_off(cx: &mut TestAppContext) {
    let mut p = Phone::new(cx, CameraState::Off);
    assert_eq!(p.goes(&[Inactive, Background, Foreground, Active]), []);
}

/// The user turned it on and left before the engine had it starting, twice.
#[gpui::test]
fn a_camera_that_goes_on_in_the_background_goes_off(cx: &mut TestAppContext) {
    let mut p = Phone::new(cx, CameraState::Off);
    assert_eq!(p.goes(&[Inactive, Background]), []);
    p.own(CameraState::Starting);
    assert_eq!(p.call.asked(), [Asked::Camera(false)]);
    p.own(CameraState::On);
    assert_eq!(p.call.asked(), [], "asked already");
    p.is_off();
    assert_eq!(p.goes(&[Foreground, Active]), [Asked::Camera(true)]);
    assert_eq!(p.goes(&[Background]), [], "not on yet");
    p.own(CameraState::Starting);
    assert_eq!(p.call.asked(), [Asked::Camera(false)]);
    p.is_off();
    assert_eq!(p.goes(&[Foreground, Active]), [Asked::Camera(true)]);
}

/// The call ended, or is another one: no camera goes on there.
#[gpui::test]
fn the_camera_does_not_follow_into_another_call(cx: &mut TestAppContext) {
    let mut p = Phone::new(cx, CameraState::On);
    assert_eq!(p.goes(&[Background]), [Asked::Camera(false)]);
    p.call.hold(fixtures::LOUNGE + 1, 2);
    p.call.asked();
    assert_eq!(p.goes(&[Foreground, Active]), []);

    let mut p = Phone::new(cx, CameraState::On);
    assert_eq!(p.goes(&[Background]), [Asked::Camera(false)]);
    p.call.set_status(CallStatus::Idle);
    p.call.hold(fixtures::LOUNGE, 2);
    p.call.asked();
    assert_eq!(p.goes(&[Foreground, Active]), [], "left and joined again");
}

/// The connection was lost meanwhile: the camera waits for the call.
#[gpui::test]
fn the_camera_waits_for_a_call_that_is_joined_again(cx: &mut TestAppContext) {
    let mut p = Phone::new(cx, CameraState::On);
    assert_eq!(p.goes(&[Background]), [Asked::Camera(false)]);
    p.call.set_status(CallStatus::Joining {
        session: session(),
        channel: ChannelId::new(fixtures::LOUNGE).unwrap(),
        moved: false,
        resumes: owncord_client::types::Resumes::default(),
    });
    assert_eq!(p.goes(&[Foreground, Active]), []);
    p.call.hold(fixtures::LOUNGE, 2);
    assert_eq!(p.call.asked(), [Asked::Camera(true)]);
}
