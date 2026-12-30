//! Shared screens on Linux: on Wayland the desktop asks the user what to
//! share and PipeWire gives the pictures (`portal.rs`); on X11 this app lists
//! the screens and windows and reads them itself (`x11.rs`). Both give plain
//! pictures: nothing is encoded here yet.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use super::rules::halvings;
use super::{Link, Preview, Request, ScreenProblem, Sink, Size, Source, SourceId};
use crate::taskbar::NativeWindow;

mod portal;
mod run;
mod x11;

pub(super) use portal::name_app;

/// Where the pictures of one share come from.
trait Pictures {
    /// Whether there is something newer than the picture taken last.
    fn changed(&mut self) -> Result<bool, ScreenProblem>;
    /// Takes the newest picture; `false` while there is none.
    fn take(&mut self) -> Result<bool, ScreenProblem>;
    /// The picture taken last.
    fn shown(&self) -> Option<Shown<'_>>;
    /// Pictures a second from now on.
    fn set_fps(&mut self, fps: u32) -> Result<(), ScreenProblem>;
    /// Shows the pointer from now on or not, where that can still change.
    fn set_cursor(&mut self, _on: bool) {}
    /// How long to wait for a change at most.
    fn patience(&self) -> Duration;
    /// What gives them, for the log.
    fn from(&self) -> &'static str;
}

/// A picture as the screen shows it: blue, green, red and a byte without
/// meaning, in rows of `stride` bytes.
struct Shown<'a> {
    bgra: &'a [u8],
    stride: usize,
    size: Size,
}

/// Whether this is a Wayland session, where only the desktop sees the
/// screen: X11 apps beside it do not.
fn wayland(var: impl Fn(&str) -> Option<String>) -> bool {
    var("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty())
        || var("XDG_SESSION_TYPE").is_some_and(|t| t.eq_ignore_ascii_case("wayland"))
}

fn on_wayland() -> bool {
    wayland(|name| std::env::var(name).ok())
}

pub(super) fn desktop_picks(_wanted: bool) -> Option<SourceId> {
    on_wayland().then(SourceId::ask)
}

pub(super) fn sources() -> Result<Vec<Source>, ScreenProblem> {
    if on_wayland() {
        Ok(Vec::new())
    } else {
        x11::sources()
    }
}

/// Not known on Wayland, where no window knows its place.
pub(super) fn window_is_on(window: NativeWindow, monitor: u64) -> bool {
    let NativeWindow::X11(window) = window;
    x11::window_is_on(window, monitor).unwrap_or(false)
}

/// Notes an error of the capture, for `map_err`.
fn noted<E: std::fmt::Display>(
    step: &'static str,
    problem: ScreenProblem,
) -> impl Fn(E) -> ScreenProblem {
    move |error| {
        tracing::info!(target: "owncord_platform", step, %error, "screen share error");
        problem
    }
}

pub(super) fn previews(
    sources: &[SourceId],
    at_least: Size,
    each: &mut dyn FnMut(usize, Preview) -> bool,
    wanted: &dyn Fn() -> bool,
) -> Result<(), ScreenProblem> {
    for (index, source) in sources.iter().enumerate() {
        if !wanted() {
            break;
        }
        // What the desktop asks about has no picture before it did.
        if matches!(source, SourceId::Portal { .. }) {
            continue;
        }
        // One that cannot be read has no picture; the others may.
        let Ok(mut pictures) = x11::Capture::start(*source, false, 1) else {
            continue;
        };
        if let Ok(true) = pictures.take()
            && let Some(shown) = pictures.shown()
            && !each(index, smaller(&shown, at_least))
        {
            break;
        }
    }
    Ok(())
}

pub(super) fn previews_show() -> bool {
    false
}

/// The picture halved as often as it still fills `at_least`.
fn smaller(shown: &Shown<'_>, at_least: Size) -> Preview {
    let (times, size) = halvings(shown.size, at_least);
    let side = 1_usize << times;
    let mut bgra = Vec::with_capacity(size.width as usize * size.height as usize * 4);
    for y in 0..size.height as usize {
        for x in 0..size.width as usize {
            // Four points of each square say enough for a small picture.
            let mut sum = [0_u32; 3];
            for (dx, dy) in [(1, 1), (3, 1), (1, 3), (3, 3)] {
                let (x, y) = (x * side + dx * side / 4, y * side + dy * side / 4);
                let pixel = (shown.bgra).get(y * shown.stride + x * 4..).unwrap_or(&[]);
                for (sum, byte) in sum.iter_mut().zip(pixel) {
                    *sum += u32::from(*byte);
                }
            }
            bgra.extend(sum.map(|sum| u8::try_from(sum / 4).unwrap_or(u8::MAX)));
            bgra.push(u8::MAX);
        }
    }
    Preview { size, bgra }
}

pub(super) fn spawn(
    request: Request,
    link: Arc<Link>,
    sink: Sink,
) -> Result<JoinHandle<()>, ScreenProblem> {
    std::thread::Builder::new()
        .name("oc-screen".into())
        .spawn(move || run::run(request, &link, sink))
        .map_err(noted("no thread", ScreenProblem::Failed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wayland_session_is_told_from_x11() {
        let with = |name: &'static str, value: &'static str| {
            wayland(move |asked| (asked == name).then(|| value.to_owned()))
        };
        assert!(with("WAYLAND_DISPLAY", "wayland-0"));
        assert!(with("XDG_SESSION_TYPE", "Wayland"));
        assert!(!with("WAYLAND_DISPLAY", ""));
        assert!(!with("XDG_SESSION_TYPE", "x11"));
        assert!(!with("DISPLAY", ":0"));
    }

    #[test]
    fn a_small_picture_has_the_colours_of_the_large_one() {
        // Left half blue, right half red, in rows with room behind them.
        let row: Vec<u8> = (0..70)
            .flat_map(|x| {
                if x < 32 {
                    [200, 0, 0, 0]
                } else {
                    [0, 0, 100, 0]
                }
            })
            .collect();
        let bgra = row.repeat(32);
        let shown = Shown {
            bgra: &bgra,
            stride: 280,
            size: Size {
                width: 64,
                height: 32,
            },
        };
        let place = Size {
            width: 16,
            height: 8,
        };
        let small = smaller(&shown, place);
        assert_eq!(small.size, place);
        assert_eq!(small.bgra.len(), 16 * 8 * 4);
        assert_eq!(small.bgra[..4], [200, 0, 0, 255]);
        assert_eq!(small.bgra[15 * 4..16 * 4], [0, 0, 100, 255]);
        // As it is when it is small already.
        let large = Size {
            width: 640,
            height: 640,
        };
        assert_eq!(smaller(&shown, large).size, shown.size);
    }
}
