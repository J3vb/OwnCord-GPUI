//! Shared screens on Windows: what can be shared, and the thread that
//! captures (`capture.rs`, `duplication.rs`), scales (`gpu.rs`) and encodes
//! (`encoder.rs`) or reads (`read.rs`). After J3vb/OwnCord `Client/src-tauri/src/windows_capture/`
//! (AGPL-3.0).
//!
//! Only these calls touch another app: listing windows with their title,
//! class, style, size and process, and Windows' own capture of the one that
//! was picked.

use std::ffi::c_void;
use std::sync::Arc;
use std::thread::JoinHandle;

use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW,
    HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextW, IsIconic, IsWindow, IsWindowVisible, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, Error, PCWSTR, factory};

use crate::com::{Com, pointer, process_of, size, written};

use super::listing::{Facts, shareable};
use super::rules::meet;
use super::{Link, Request, ScreenProblem, Sink, Size, Source, SourceId};
use crate::taskbar::NativeWindow;

mod capture;
mod duplication;
mod encoder;
mod gpu;
mod own_picture;
mod picker;
mod pictures;
mod previews;
mod read;
mod run;
#[cfg(test)]
mod tests;

/// Notes an error of the capture, for `map_err`.
fn failed(step: &'static str) -> impl Fn(Error) -> ScreenProblem {
    noted(step, ScreenProblem::Failed)
}

fn noted(step: &'static str, problem: ScreenProblem) -> impl Fn(Error) -> ScreenProblem {
    move |error| {
        tracing::info!(target: "owncord_platform", step, %error, "screen share error");
        problem
    }
}

/// A screen.
struct Monitor {
    handle: HMONITOR,
    number: u32,
    size: Size,
    refresh: Option<u32>,
}

/// A handle as the number the ids carry.
fn number(handle: *mut c_void) -> u64 {
    handle.addr() as u64
}

/// Room in the lists a callback fills: more windows than anybody has open.
const MOST: usize = 10_000;

unsafe extern "system" fn note_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    list: LPARAM,
) -> BOOL {
    let list: *mut Vec<HMONITOR> = std::ptr::with_exposed_provenance_mut(list.0.cast_unsigned());
    // SAFETY: `monitors` passes its own list, which nothing else uses until
    // the enumeration returned.
    let list = unsafe { &mut *list };
    list.push(monitor);
    (list.len() < MOST).into()
}

fn monitors() -> Vec<Monitor> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    let list = LPARAM((&raw mut handles).expose_provenance().cast_signed());
    // SAFETY: the callback only uses `handles`, which outlives the call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(note_monitor), list) };
    let mut monitors: Vec<_> = handles.into_iter().filter_map(monitor).collect();
    monitors.sort_by_key(|m| (m.number == 0, m.number));
    monitors
}

fn monitor(handle: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size::<MONITORINFOEXW>();
    // SAFETY: the structure says its size, which tells the call that it is
    // the longer of the two it takes.
    let known = unsafe { GetMonitorInfoW(handle, (&raw mut info).cast::<MONITORINFO>()) };
    if !known.as_bool() {
        return None;
    }
    let mut mode = DEVMODEW {
        dmSize: u16::try_from(size_of::<DEVMODEW>()).unwrap_or(0),
        ..DEVMODEW::default()
    };
    // SAFETY: the name is null-terminated, and `mode` says its size.
    let known = unsafe {
        EnumDisplaySettingsW(
            PCWSTR(info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &raw mut mode,
        )
    };
    known.as_bool().then(|| Monitor {
        handle,
        number: display_number(&info.szDevice),
        size: Size {
            width: mode.dmPelsWidth,
            height: mode.dmPelsHeight,
        },
        // 0 and 1 stand for "whatever the hardware does".
        refresh: (mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency),
    })
}

/// 2 for `\\.\DISPLAY2`, 0 for a name without a number.
fn display_number(device: &[u16]) -> u32 {
    let name = String::from_utf16_lossy(device);
    let name = name.trim_end_matches('\0');
    let digits = name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    name.get(digits..).and_then(|n| n.parse().ok()).unwrap_or(0)
}

unsafe extern "system" fn note_window(window: HWND, list: LPARAM) -> BOOL {
    let list: *mut Vec<HWND> = std::ptr::with_exposed_provenance_mut(list.0.cast_unsigned());
    // SAFETY: `all_windows` passes its own list, which nothing else uses until
    // the enumeration returned.
    let list = unsafe { &mut *list };
    list.push(window);
    (list.len() < MOST).into()
}

/// Every window there is, from front to back.
fn all_windows() -> Vec<HWND> {
    let mut handles: Vec<HWND> = Vec::new();
    let list = LPARAM((&raw mut handles).expose_provenance().cast_signed());
    // SAFETY: the callback only uses `handles`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(note_window), list) };
    handles
}

/// The windows that can be shared, from front to back.
fn windows() -> Vec<Source> {
    let own = std::process::id();
    all_windows()
        .into_iter()
        .map(|window| (window, facts(window)))
        .filter(|(_, facts)| shareable(facts, own))
        .map(|(window, facts)| Source {
            id: SourceId::Window {
                window: number(window.0),
                process: facts.process,
            },
            title: facts.title,
            number: 0,
            size: Size {
                width: facts.width,
                height: facts.height,
            },
            refresh: None,
        })
        .collect()
}

fn facts(window: HWND) -> Facts {
    let (mut title, mut class) = ([0; 512], [0; 256]);
    // SAFETY: the buffer and its length go together; a dead window gives 0.
    // The text comes from what Windows keeps: the other app is not asked.
    let title_length = unsafe { GetWindowTextW(window, &mut title) };
    // SAFETY: as above.
    let class_length = unsafe { GetClassNameW(window, &mut class) };
    let mut rect = RECT::default();
    // SAFETY: `rect` is valid for the call; a dead window leaves it empty.
    let _ = unsafe { GetWindowRect(window, &raw mut rect) };
    let mut cloaked = 0_u32;
    // SAFETY: the value asked for has the size given.
    let _ = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size::<u32>(),
        )
    };
    // SAFETY: a plain question; a dead window gives 0.
    let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) }.cast_unsigned() as u64;
    let has = |flag: u32| style & u64::from(flag) != 0;
    // SAFETY: a plain question; a dead window gives an error.
    let owner = unsafe { GetWindow(window, GW_OWNER) };
    // SAFETY: a plain question; a dead window gives false.
    let visible = unsafe { IsWindowVisible(window) }.as_bool();
    // SAFETY: as above.
    let minimised = unsafe { IsIconic(window) }.as_bool();
    Facts {
        process: process_of(window),
        title: written(&title, title_length),
        class: written(&class, class_length),
        visible,
        cloaked: cloaked != 0,
        tool: has(WS_EX_TOOLWINDOW.0),
        app: has(WS_EX_APPWINDOW.0),
        owned: owner.is_ok_and(|o| !o.is_invalid()),
        width: u32::try_from(rect.right.saturating_sub(rect.left)).unwrap_or(0),
        height: u32::try_from(rect.bottom.saturating_sub(rect.top)).unwrap_or(0),
        minimised,
    }
}

pub(super) fn sources() -> Result<Vec<Source>, ScreenProblem> {
    let _com = Com::start();
    let screens = monitors().into_iter().map(|m| Source {
        id: SourceId::Screen {
            monitor: number(m.handle.0),
        },
        title: String::new(),
        number: m.number,
        size: m.size,
        refresh: m.refresh,
    });
    Ok(screens.chain(windows()).collect())
}

/// The screen a source is on.
fn monitor_of(source: SourceId) -> Option<HMONITOR> {
    match source {
        SourceId::Screen { monitor } => monitors()
            .into_iter()
            .map(|m| m.handle)
            .find(|m| number(m.0) == monitor),
        SourceId::Window { window, .. } => {
            // SAFETY: a plain question; a dead window gives the nearest.
            Some(unsafe { MonitorFromWindow(HWND(pointer(window)), MONITOR_DEFAULTTONEAREST) })
        }
        SourceId::Portal { .. } => None,
    }
}

/// Whether any of `window` is on the screen `monitor`.
pub(super) fn window_is_on(window: NativeWindow, monitor: u64) -> bool {
    let NativeWindow::Win32(window) = window;
    let window = HWND(std::ptr::with_exposed_provenance_mut(
        window.cast_unsigned(),
    ));
    let screen = monitor_of(SourceId::Screen { monitor });
    let mut info = MONITORINFO {
        cbSize: size::<MONITORINFO>(),
        ..MONITORINFO::default()
    };
    let mut rect = RECT::default();
    // SAFETY: the structure says its size; a dead screen is refused.
    let known = screen.is_some_and(|s| unsafe { GetMonitorInfoW(s, &raw mut info) }.as_bool());
    // SAFETY: `rect` is valid for the call; a dead window is refused.
    let placed = unsafe { GetWindowRect(window, &raw mut rect) }.is_ok();
    let area = |r: RECT| [r.left, r.top, r.right, r.bottom];
    known && placed && meet(area(rect), area(info.rcMonitor))
}

/// Whether the source is a window that its app hid. One that is minimised or
/// on another desktop still counts as visible.
fn hidden(source: SourceId) -> bool {
    let SourceId::Window { window, .. } = source else {
        return false;
    };
    // SAFETY: a plain question; a dead window gives false.
    !unsafe { IsWindowVisible(HWND(pointer(window))) }.as_bool()
}

/// The source as Windows' capture takes it, when it still is what was
/// listed.
fn item(source: SourceId) -> Result<GraphicsCaptureItem, ScreenProblem> {
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(noted("capture item", ScreenProblem::Unsupported))?;
    let gone = noted("capture item", ScreenProblem::Gone);
    match source {
        SourceId::Screen { .. } => {
            let monitor = monitor_of(source).ok_or(ScreenProblem::Gone)?;
            // SAFETY: a screen Windows just listed; a dead one is refused.
            unsafe { interop.CreateForMonitor(monitor) }.map_err(gone)
        }
        SourceId::Window { window, process } => {
            let window = HWND(pointer(window));
            // SAFETY: a plain question about any value.
            let alive = unsafe { IsWindow(Some(window)) }.as_bool();
            let owner = process_of(window);
            if !alive || owner != process || owner == std::process::id() {
                return Err(ScreenProblem::Gone);
            }
            // SAFETY: a window handle; a dead one is refused.
            unsafe { interop.CreateForWindow(window) }.map_err(gone)
        }
        SourceId::Portal { .. } => Err(ScreenProblem::Unsupported),
    }
}

/// The app's own picker does, unless Windows' own is `wanted`.
pub(super) fn desktop_picks(wanted: bool) -> Option<SourceId> {
    wanted.then(SourceId::ask)
}

pub(in crate::capture::screen) use previews::{previews, previews_show};

pub(super) fn spawn(
    request: Request,
    link: Arc<Link>,
    sink: Sink,
) -> Result<JoinHandle<()>, ScreenProblem> {
    std::thread::Builder::new()
        .name("oc-screen".into())
        .spawn(move || run::run(request, &link, sink))
        .map_err(|error| {
            tracing::warn!(target: "owncord_platform", %error, "no thread for the screen share");
            ScreenProblem::Failed
        })
}
