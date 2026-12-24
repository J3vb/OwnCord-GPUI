//! Where the main window opens and stood (D-236): the place in
//! `layout.json`, or the middle of the main screen when there is none yet or
//! its screen is gone.

use gpui::{App, Bounds, Context, DisplayId, Pixels, Size, Window, WindowBounds, point, px, size};
use owncord_client::layout::{MAX_WINDOW_SIDE, WindowPlace};

use owncord_viewmodel::ViewModels;

use crate::window::shell::AppShell;

/// How much of the title bar must be on a screen for the user to reach it.
const REACH: Size<Pixels> = Size {
    width: px(120.),
    height: px(24.),
};

/// Where to open the window, and on which screen: as `saved`, else `default`
/// large. Windows opens it on the main screen unless told which one.
pub fn opening(
    saved: Option<WindowPlace>,
    default: Size<Pixels>,
    min: Size<Pixels>,
    cx: &App,
) -> (WindowBounds, Option<DisplayId>) {
    let Some(place) = saved else {
        return (WindowBounds::centered(None, default, cx), None);
    };
    let screens = cx.displays();
    let screens = screens.iter().map(|d| (d.id(), d.visible_bounds()));
    let main = cx.primary_display().map(|d| d.bounds());
    let (bounds, screen) = match on_screen(place, min, screens) {
        Ok((bounds, screen)) => (bounds, Some(screen)),
        Err(wanted) => {
            let fits = main.map_or(wanted, |m| wanted.min(&m.size));
            (Bounds::centered(None, fits.max(&min), cx), None)
        }
    };
    let bounds = if place.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    (bounds, screen)
}

/// `place` and the one of `screens` most of it is on, when its title bar can
/// be reached there, else only the size it wants.
fn on_screen<S>(
    place: WindowPlace,
    min: Size<Pixels>,
    screens: impl IntoIterator<Item = (S, Bounds<Pixels>)>,
) -> Result<(Bounds<Pixels>, S), Size<Pixels>> {
    #[expect(clippy::cast_precision_loss, reason = "bounded by the layout file")]
    let (origin, wanted) = (
        point(px(place.x as f32), px(place.y as f32)),
        size(px(place.width as f32), px(place.height as f32)).max(&min),
    );
    let window = Bounds::new(origin, wanted);
    let bar = Bounds::new(origin, size(wanted.width, REACH.height));
    let on = |screen: &Bounds<Pixels>| {
        let seen = screen.intersect(&window).size;
        f32::from(seen.width) * f32::from(seen.height)
    };
    (screens.into_iter())
        .filter(|(_, screen)| {
            let seen = screen.intersect(&bar).size;
            seen.width >= REACH.width && seen.height >= REACH.height
        })
        .max_by(|(_, a), (_, b)| on(a).total_cmp(&on(b)))
        .map(|(id, screen)| (fitted(window, min, screen), id))
        .ok_or(wanted)
}

/// `window` no larger than `screen`. One that shrinks or has its middle
/// elsewhere moves onto the screen: Windows takes no other place for it.
fn fitted(window: Bounds<Pixels>, min: Size<Pixels>, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let size = window.size.min(&screen.size).max(&min);
    if size == window.size && screen.contains(&window.center()) {
        return window;
    }
    let last = point(screen.right() - size.width, screen.bottom() - size.height);
    Bounds::new(window.origin.min(&last).max(&screen.origin), size)
}

/// Keeps where `window` stands each time it moves, grows or is maximized.
pub fn follow(models: &gpui::Entity<ViewModels>, window: &mut Window, cx: &mut Context<AppShell>) {
    let layout = models.read(cx).layout.clone();
    // Ends with the window.
    cx.observe_window_bounds(window, move |_, window, cx| {
        // X11 reports a full screen as a normal window that large, so the
        // place it had before full screen is the one to keep.
        if window.is_fullscreen() {
            return;
        }
        // With its shadow, as `opening` gives it back.
        if let Some(place) = place_of(window.window_bounds()) {
            // Nothing draws by it: no notify.
            layout.update(cx, |l, _| {
                let place = keep_size_underneath(place, l.window());
                l.set_window(place)
            });
        }
    })
    .detach();
}

/// Linux: a maximized window may report the whole screen as its place (X11),
/// so it keeps the one it had before.
fn keep_size_underneath(now: WindowPlace, before: Option<WindowPlace>) -> WindowPlace {
    let whole = cfg!(target_os = "linux") && now.maximized;
    before.filter(|_| whole).map_or(now, |b| WindowPlace {
        maximized: true,
        ..b
    })
}

/// The place to keep for a window at `bounds`; `None` for one without a
/// size yet.
fn place_of(bounds: WindowBounds) -> Option<WindowPlace> {
    let b = bounds.get_bounds();
    let side = |p: Pixels| {
        let side = f32::from(p).round();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "inside the range checked here"
        )]
        (side >= 1. && side <= MAX_WINDOW_SIDE as f32).then_some(side as u32)
    };
    #[expect(clippy::cast_possible_truncation, reason = "`as` saturates")]
    let edge = |p: Pixels| f32::from(p).round() as i32;
    Some(WindowPlace {
        x: edge(b.origin.x),
        y: edge(b.origin.y),
        width: side(b.size.width)?,
        height: side(b.size.height)?,
        maximized: matches!(bounds, WindowBounds::Maximized(_)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Size<Pixels> = Size {
        width: px(480.),
        height: px(360.),
    };

    fn place(x: i32, y: i32) -> WindowPlace {
        WindowPlace {
            x,
            y,
            width: 1100,
            height: 700,
            maximized: false,
        }
    }

    fn screen(x: f32) -> (f32, Bounds<Pixels>) {
        let bounds = Bounds::new(point(px(x), px(0.)), size(px(1920.), px(1080.)));
        (x, bounds)
    }

    #[test]
    fn a_window_on_a_second_screen_comes_back_there() {
        let both = [screen(0.), screen(-1920.)];
        let (back, on) = on_screen(place(-1800, 60), MIN, both).unwrap();
        assert_eq!(on, -1920.);
        assert_eq!(back.origin, point(px(-1800.), px(60.)));
        assert_eq!(
            place_of(WindowBounds::Windowed(back)),
            Some(place(-1800, 60))
        );
        assert!(place_of(WindowBounds::Maximized(back)).unwrap().maximized);
        assert_eq!(place_of(WindowBounds::default()), None);
    }

    /// Edge case: the screen is smaller than it was, or the window stood
    /// half on it.
    #[test]
    fn a_window_is_made_to_fit_the_screen_it_opens_on() {
        let both = [screen(0.), screen(1920.)];
        let mut large = place(1900, 40);
        (large.width, large.height) = (2500, 1400);
        let (fits, on) = on_screen(large, MIN, both).unwrap();
        assert_eq!((fits, on), (screen(1920.).1, 1920.));

        let half = on_screen(place(1400, 900), MIN, [screen(0.)]).unwrap().0;
        assert_eq!(half.origin, point(px(820.), px(380.)));
        assert_eq!(half.size, size(px(1100.), px(700.)));
        let across = on_screen(place(1400, 60), MIN, both).unwrap();
        assert_eq!(across.1, 1920., "most of it");
        assert_eq!(across.0.origin, point(px(1400.), px(60.)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_maximized_window_keeps_the_size_underneath() {
        let whole = WindowPlace {
            width: 1920,
            height: 1080,
            maximized: true,
            ..place(0, 0)
        };
        let kept = keep_size_underneath(whole, Some(place(60, 60)));
        assert_eq!((kept.width, kept.x, kept.maximized), (1100, 60, true));
        assert_eq!(keep_size_underneath(whole, None), whole);
        assert_eq!(
            keep_size_underneath(place(9, 9), Some(place(60, 60))),
            place(9, 9)
        );
    }

    /// Edge case: the screen it stood on is gone, or its title bar is out of
    /// reach. Only the size comes back, never under the smallest.
    #[test]
    fn a_window_nobody_can_reach_keeps_only_its_size() {
        let one = [screen(0.)];
        let wanted = Err(size(px(1100.), px(700.)));
        assert_eq!(on_screen(place(-1800, 60), MIN, one), wanted);
        assert_eq!(on_screen(place(1900, 60), MIN, one), wanted, "a sliver");
        assert_eq!(on_screen(place(100, -300), MIN, one), wanted, "above it");
        assert_eq!(
            on_screen(place(100, 60), MIN, one.into_iter().take(0)),
            wanted
        );
        let tiny = WindowPlace {
            width: 10,
            height: 10,
            ..place(-1800, 60)
        };
        assert_eq!(on_screen(tiny, MIN, one), Err(MIN));
    }
}
