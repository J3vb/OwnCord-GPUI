//! The button from a phone's front camera to its back one.

use owncord_client::types::Facing;

use super::*;

/// The cameras the system has now.
pub(super) type List = Rc<RefCell<Vec<DeviceInfo>>>;

fn one(id: &str, name: &str, facing: Option<Facing>) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(id.into()),
        name: name.into(),
        kind: DeviceKind::Camera,
        is_default: false,
        facing,
    }
}

/// That of a PC.
pub(super) fn desk() -> List {
    Rc::new(RefCell::new(vec![one("cam-1", "Desk camera", None)]))
}

impl Call {
    /// On a phone, with its camera on as given.
    fn phone(cx: &mut TestAppContext, own: CameraState) -> Self {
        let mut c = Self::open(cx, CameraState::Off, size(px(575.), px(800.)));
        *c.cameras.borrow_mut() = vec![
            one("front", "Front Camera", Some(Facing::Front)),
            one("back", "Back Camera", Some(Facing::Back)),
            one("wide", "Back Ultra Wide Camera", Some(Facing::Back)),
        ];
        c.own_camera(own);
        c
    }

    pub(super) fn own_camera(&mut self, own: CameraState) {
        self.vcx.update(|_, cx| {
            fixtures::call_with_camera(&self.models, session(), Duration::from_secs(5), own, cx);
        });
        self.frames(1);
    }

    fn picked(&self) -> String {
        self.store.device(DeviceKind::Camera).0
    }
}

/// The default camera counts as the front one; a second press goes back.
#[gpui::test]
fn the_flip_goes_to_the_back_camera_and_back(cx: &mut TestAppContext) {
    let mut c = Call::phone(cx, CameraState::On);
    assert_eq!(c.picked(), "");
    c.click("call-camera-flip");
    assert_eq!(c.picked(), "back");
    c.click("call-camera-flip");
    assert_eq!(c.picked(), "front");

    // From the other back camera, which only the list offers.
    let picked = (c.store).pick_device(DeviceKind::Camera, "wide", "Back Ultra Wide Camera");
    assert_eq!(picked, Ok(true));
    c.click("call-camera-flip");
    assert_eq!(c.picked(), "front");
    // One that is no longer there counts as the front one.
    let picked = (c.store).pick_device(DeviceKind::Camera, "gone", "Gone");
    assert_eq!(picked, Ok(true));
    c.click("call-camera-flip");
    assert_eq!(c.picked(), "back");
    assert_eq!(c.asked(), [], "the camera stays on");
}

/// It is there only while the camera is on and both sides have one, and all
/// buttons stay in the bar beside it.
#[gpui::test]
fn the_flip_shows_only_where_there_is_another_side(cx: &mut TestAppContext) {
    let mut c = Call::phone(cx, CameraState::Off);
    assert!(!c.shown("call-camera-flip"), "the camera is off");
    c.own_camera(CameraState::On);
    assert!(c.shown("call-camera-flip"));
    let (dock, leave) = (c.bounds("call-dock"), c.bounds("call-leave"));
    assert!(leave.right() <= dock.right(), "{leave:?} in {dock:?}");

    c.own_camera(CameraState::Off);
    c.cameras.borrow_mut().truncate(1);
    c.own_camera(CameraState::On);
    assert!(!c.shown("call-camera-flip"), "only a front camera");

    let mut c = Call::standard(cx);
    assert!(!c.shown("call-camera-flip"), "a PC");
}
