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
        (12, "tile-person-12", size(px(642.), px(700.))),
        (60, "tile-person-60", size(px(1280.), px(800.))),
    ] {
        let mut c = Call::voices(cx, people, window);
        let view = c.bounds("call-cards");
        let first = c.bounds("tile-person-1");
        assert!(first.top() >= view.top(), "{first:?} in {view:?}");
        assert!(c.bounds(last).bottom() > view.bottom(), "they fit");
        c.scroll_down("call-cards");
        let end = c.bounds(last).bottom();
        let below = view.bottom() - end;
        assert!((px(0.)..px(13.)).contains(&below), "{end:?} in {view:?}");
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

/// So can every app with sound: the words above them scroll away.
#[gpui::test]
fn the_music_picker_fits_a_small_window(cx: &mut TestAppContext) {
    // Beside the column of the test window the button has no room there.
    let mut c = Call::open(cx, CameraState::Off, size(px(900.), LEAST.height));
    c.many_apps(12);
    c.click("call-music");
    c.vcx.simulate_resize(LEAST);
    c.vcx.run_until_parked();
    let all = Bounds::from_corners(Point::default(), point(LEAST.width, LEAST.height));
    let picker = c.bounds("music-picker");
    assert!(picker.is_contained_within(&all), "{picker:?} in {all:?}");
    for button in ["music-close", "music-refresh", "music-cancel", "music-go"] {
        let at = c.bounds(button);
        assert!(at.is_contained_within(&picker), "{button}: {at:?}");
    }
    let view = c.scroll_down("music-apps");
    assert!(view.is_contained_within(&picker), "{view:?}");
    let seen = |c: &mut Call, row: &'static str| {
        // One above the window is not drawn at all.
        let at = c.vcx.debug_bounds(row);
        at.is_some_and(|at| at.is_contained_within(&view.dilate(px(0.5))))
    };
    for row in ["music-app-9", "music-app-10", "music-app-11"] {
        assert!(seen(&mut c, row), "{row}: room for more than the words");
    }
    // The arrows bring the picked one into view.
    assert!(!seen(&mut c, "music-picked"));
    for key in ["home", "end"] {
        c.press(key);
        assert!(seen(&mut c, "music-picked"), "{key}");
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

/// The faces of the three sizes are drawn with a line, and a line without a
/// colour of its own is not seen.
#[gpui::test]
fn the_sizes_of_a_tile_can_be_told_apart(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.with_stage(Some(camera(2)));
    let at = c.center("tile-camera-2");
    c.hover(at);
    let faces = ["tile-small", "tile-medium", "tile-large"].map(|name| {
        let button = c.bounds(name);
        let (quads, scale) =
            (c.vcx).update(|window, _| (window.painted_quads(), window.scale_factor()));
        let button = button.scale(scale);
        let lines = quads.into_iter().filter(|q| {
            let line = q.border_widths.top.0 > 0. && !q.border_color.is_transparent();
            line && button.contains(&q.bounds.center())
        });
        // The button's own line is as wide as the button.
        let width = lines
            .map(|q| q.bounds.size.width.0 / scale)
            .fold(f32::MAX, f32::min);
        width.round()
    });
    assert!(faces[0] < faces[1] && faces[1] < faces[2], "{faces:?}");
    assert!(faces[2] < 16., "{faces:?}");
}
