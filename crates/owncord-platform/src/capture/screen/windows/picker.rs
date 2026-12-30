//! Windows' own picker: the user picks a screen or window in a dialog of
//! Windows, which gives this app only the one that was picked.

use std::sync::{Arc, Mutex};

use windows::Graphics::Capture::{GraphicsCaptureItem, GraphicsCapturePicker};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::UI::Shell::IInitializeWithWindow;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindowVisible};
use windows::core::{Interface, Result as Answer};

use super::run::NAP;
use super::{all_windows, failed, item, monitors, noted, number};
use crate::com::process_of;
use crate::screen::{Link, ScreenProblem, SourceId, lock};

/// What the user picked.
pub(super) struct Picked {
    pub(super) item: GraphicsCaptureItem,
    /// The screen it is, when known.
    pub(super) monitor: Option<HMONITOR>,
    /// It is a window.
    pub(super) window: bool,
}

impl Picked {
    /// What is shared, asked for as `asked`: a known screen has the same ways
    /// out as one from our own list when its capture does not work.
    pub(super) fn source(&self, asked: SourceId) -> SourceId {
        self.monitor.map_or(asked, |monitor| SourceId::Screen {
            monitor: number(monitor.0),
        })
    }
}

/// Opens the dialog and waits for the answer; `None` when the owner of the
/// share ended it before.
///
/// # Errors
///
/// Why nothing was picked: the user closed it, or this Windows has none.
pub(super) fn ask(link: &Arc<Link>) -> Result<Option<Picked>, ScreenProblem> {
    let unsupported = || noted("the picker of Windows", ScreenProblem::Unsupported);
    let picker = GraphicsCapturePicker::new().map_err(unsupported())?;
    let over = picker
        .cast::<IInitializeWithWindow>()
        .map_err(unsupported())?;
    let owner = own_window().ok_or(ScreenProblem::Failed)?;
    // SAFETY: a window of this app; a dead one is refused.
    unsafe { over.Initialize(owner) }.map_err(failed("the picker's window"))?;
    let asked = picker.PickSingleItemAsync().map_err(unsupported())?;
    let answer = Arc::<Mutex<Option<Answer<GraphicsCaptureItem>>>>::default();
    let (told, ring) = (Arc::clone(&answer), Arc::clone(link));
    asked
        .when(move |picked| {
            *lock(&told) = Some(picked);
            ring.bell.ring();
        })
        .map_err(failed("the picker's answer"))?;
    loop {
        link.alive();
        if link.stopped() {
            let _ = asked.Cancel();
            return Ok(None);
        }
        let picked = lock(&answer).take();
        if let Some(picked) = picked {
            // Closed without a pick: nothing came, and nothing went wrong.
            return match picked {
                Err(nothing) if nothing.code().is_ok() => Err(ScreenProblem::Declined),
                picked => picked.map(about).map(Some).map_err(failed("the pick")),
            };
        }
        link.bell.wait(NAP);
    }
}

/// The window of this app that the dialog belongs to: the one in front.
fn own_window() -> Option<HWND> {
    let own = |window: &HWND| process_of(*window) == std::process::id();
    // SAFETY: a plain question.
    let front = unsafe { GetForegroundWindow() };
    // SAFETY: a plain question; a dead window gives false.
    let shows = |window: &HWND| unsafe { IsWindowVisible(*window) }.as_bool();
    Some(front)
        .filter(own)
        .or_else(|| all_windows().into_iter().find(|w| own(w) && shows(w)))
}

/// Windows does not say which screen or window an item is. A screen has the
/// name and size of the item this app makes for it.
fn about(picked: GraphicsCaptureItem) -> Picked {
    let face = |item: &GraphicsCaptureItem| {
        let size = item.Size().ok()?;
        Some((item.DisplayName().ok()?, size.Width, size.Height))
    };
    let own = face(&picked);
    let same = |monitor: &HMONITOR| {
        let monitor = number(monitor.0);
        let item = item(SourceId::Screen { monitor });
        own.is_some() && item.is_ok_and(|item| face(&item) == own)
    };
    let mut screens = monitors().into_iter().map(|m| m.handle).filter(same);
    let (first, twin) = (screens.next(), screens.next());
    Picked {
        item: picked,
        monitor: first.filter(|_| twin.is_none()),
        window: first.is_none(),
    }
}
