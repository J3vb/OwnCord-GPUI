//! The call where there is little room for it.

use gpui::Bounds;
use owncord_client::types::SoundShareState;

use super::*;

impl Call {
    pub(super) fn bounds(&mut self, name: &'static str) -> Bounds<Pixels> {
        self.vcx.run_until_parked();
        let bounds = self.vcx.debug_bounds(name);
        bounds.unwrap_or_else(|| panic!("no {name}"))
    }

    /// Only voices: so many people, nobody with video.
    fn voices(cx: &mut TestAppContext, people: i64, window: Size<Pixels>) -> Self {
        let mut c = Self::open(cx, CameraState::Off, window);
        c.vcx
            .update(|_, cx| fixtures::lounge(&c.models, session(), people, &[], &[], cx));
        c
    }

    /// Scrolls `name` to its end.
    fn scroll_down(&mut self, name: &'static str) -> Bounds<Pixels> {
        let view = self.bounds(name);
        self.vcx.simulate_event(gpui::ScrollEvent {
            position: view.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-9000.))),
            ..Default::default()
        });
        view
    }
}

/// More people than fit start at the first one; the last is a scroll away.
#[gpui::test]
fn the_first_people_of_a_large_call_are_seen(cx: &mut TestAppContext) {
    for (people, last, window) in [
        (6, "tile-person-6", size(px(642.), px(700.))),
        (30, "tile-person-30", size(px(1280.), px(800.))),
    ] {
        let mut c = Call::voices(cx, people, window);
        let view = c.bounds("call-cards");
        let first = c.bounds("tile-person-1");
        assert!(first.top() >= view.top(), "{first:?} in {view:?}");
        assert!(c.bounds(last).bottom() > view.bottom(), "they fit");
        c.scroll_down("call-cards");
        let end = c.bounds(last).bottom();
        assert!((end - view.bottom()).abs() < px(1.), "{end:?} in {view:?}");
    }
}

/// A few stand in the middle.
#[gpui::test]
fn a_few_people_are_in_the_middle(cx: &mut TestAppContext) {
    let mut c = Call::voices(cx, 2, size(px(1200.), px(800.)));
    let (view, one) = (c.bounds("call-cards"), c.bounds("tile-person-1"));
    assert!((view.center().y - one.center().y).abs() < px(1.));
    let both = one.union(&c.bounds("tile-person-2"));
    assert!((view.center().x - both.center().x).abs() < px(1.));
}

/// The buttons of the call stay side by side in the bar at every width, the
/// line about the call between them.
#[gpui::test]
fn the_buttons_of_the_call_stay_in_the_bar(cx: &mut TestAppContext) {
    // The window has a column of 200 beside the call.
    for width in [380., 420., 480., 508., 540., 572., 620.].map(|w| w + 200.) {
        let mut c = Call::open(cx, CameraState::Off, size(px(width), px(600.)));
        c.reconnects();
        let (dock, leave) = (c.bounds("call-dock"), c.bounds("call-leave"));
        assert!(leave.right() <= dock.right(), "{leave:?} in {dock:?}");
        let (people, line) = (c.bounds("call-people"), c.bounds("call-line"));
        let phase = c.bounds("call-phase");
        for part in [line, phase] {
            assert!(part.left() >= people.right(), "{part:?} at {width}");
            assert!(part.right() <= leave.left(), "{part:?} at {width}");
        }
        assert!(phase.size.width > px(10.), "{phase:?} at {width}");
    }
}

/// The least size of the call's own window.
const LEAST: Size<Pixels> = Size {
    width: px(420.),
    height: px(320.),
};

/// Every choice of the picker can be reached in a small window.
#[gpui::test]
fn the_share_picker_fits_a_small_window(cx: &mut TestAppContext) {
    for window in [LEAST, size(px(900.), px(320.))] {
        let mut c = Call::open(cx, CameraState::Off, window);
        c.click("call-screen");
        let all = Bounds::from_corners(Point::default(), point(window.width, window.height));
        let picker = c.bounds("share-picker");
        assert!(picker.is_contained_within(&all), "{picker:?} in {all:?}");
        for button in ["share-close", "share-cancel", "share-go", "share-source-0"] {
            let at = c.bounds(button);
            assert!(at.is_contained_within(&picker), "{button}: {at:?}");
        }
        let narrow = window == LEAST;
        let view = c.scroll_down(if narrow { "share-sources" } else { "share-how" });
        assert!(view.is_contained_within(&picker), "{view:?}");
        for choice in ["share-quality-3", "share-fps-2", "share-sound"] {
            let at = c.bounds(choice);
            assert!(at.is_contained_within(&view), "{choice}: {at:?}");
        }
    }
}

/// The card stays in the window with its title and its buttons: what does not
/// fit between them is a scroll away.
#[gpui::test]
fn the_share_card_fits_a_low_window(cx: &mut TestAppContext) {
    for (height, fits) in [(320., false), (700., true)] {
        let mut c = Call::open(cx, CameraState::Off, size(px(620.), px(height)));
        c.click("call-screen");
        c.click("share-go");
        c.sharing(ScreenShareState::On, SoundShareState::On);
        c.click("call-screen");
        let card = c.bounds("share-card");
        assert!(card.top() >= px(0.), "{card:?}");
        for part in ["share-card-title", "share-change", "share-stop"] {
            let at = c.bounds(part);
            assert!(at.is_contained_within(&card), "{part}: {at:?} in {card:?}");
        }
        let rest = c.bounds("share-card-rest");
        assert!(rest.is_contained_within(&card), "{rest:?} in {card:?}");
        let last = c.bounds("share-card-quality-3");
        assert_eq!(last.is_contained_within(&rest), fits, "{last:?}");
        c.scroll_down("share-card-rest");
        let last = c.bounds("share-card-quality-3");
        assert!(last.is_contained_within(&rest), "{last:?} in {rest:?}");
    }
}
