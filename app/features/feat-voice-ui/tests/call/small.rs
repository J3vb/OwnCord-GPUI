//! The call where there is little room for it.

use gpui::Bounds;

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
        c.vcx.simulate_event(gpui::ScrollEvent {
            position: view.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-9000.))),
            ..Default::default()
        });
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
