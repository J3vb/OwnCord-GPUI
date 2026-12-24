//! The sound of other apps on Windows: who has the output open
//! (`sessions.rs`), and Windows' own capture of a process and what it
//! started, or of everything but that (`loopback.rs`). After J3vb/OwnCord
//! `Client/src-tauri/src/windows_app_audio/{windows_impl,windows_music}.rs`
//! (AGPL-3.0).
//!
//! Nothing is put into another process. Other processes are only asked for
//! their number, their parent, their age and the file they run.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetShellWindow, IsWindow,
};
use windows::core::{BOOL, Error, PWSTR};

use crate::com::{Com, Owned, pointer, process_of, size, written};

use super::rules::{FIRST_BUILD, Family, Parents, file_name, player};
use super::{App, Sink, SoundProblem, Stop, Target, again};

mod icon;
mod loopback;
mod sessions;
#[cfg(test)]
mod tests;

/// Notes an error, for `map_err`.
fn failed(step: &'static str) -> impl Fn(Error) -> SoundProblem {
    move |error| {
        tracing::info!(target: "owncord_platform", step, %error, "app sound error");
        SoundProblem::Failed
    }
}

pub(super) fn available() -> bool {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size::<OSVERSIONINFOW>(),
        ..OSVERSIONINFOW::default()
    };
    // SAFETY: the structure says its size.
    let known = unsafe { RtlGetVersion(&raw mut version) };
    known.is_ok() && version.dwBuildNumber >= FIRST_BUILD
}

/// The process that started each process there is.
fn parents() -> Result<Parents, SoundProblem> {
    // SAFETY: a plain call; the handle is closed by `Owned`.
    let all = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    let all = Owned(all.map_err(failed("list of processes"))?);
    let mut entry = PROCESSENTRY32W {
        dwSize: size::<PROCESSENTRY32W>(),
        ..PROCESSENTRY32W::default()
    };
    let mut parents = Parents::new();
    // SAFETY: a live list, and a structure that says its size.
    let mut more = unsafe { Process32FirstW(all.0, &raw mut entry) };
    while more.is_ok() {
        parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
        // SAFETY: as above.
        more = unsafe { Process32NextW(all.0, &raw mut entry) };
    }
    Ok(parents)
}

fn open(process: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<Owned> {
    // SAFETY: a plain call; the handle is closed by `Owned`.
    unsafe { OpenProcess(access, false, process) }
        .ok()
        .map(Owned)
}

/// When a process was made; `None` when it is gone or may not be asked.
fn created(process: u32) -> Option<u64> {
    let process = open(process, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut times = [FILETIME::default(); 4];
    let [made, ended, kernel, user] = &mut times;
    // SAFETY: a live handle and four valid places.
    unsafe { GetProcessTimes(process.0, made, ended, kernel, user) }.ok()?;
    Some(u64::from(made.dwHighDateTime) << 32 | u64::from(made.dwLowDateTime))
}

/// The path of the file a process runs.
fn path(process: &Owned) -> Option<String> {
    let mut buffer = vec![0_u16; 32_768];
    let mut length = u32::try_from(buffer.len()).ok()?;
    // SAFETY: a live handle, and a buffer with its length.
    let known = unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &raw mut length,
        )
    };
    known.ok()?;
    Some(written(&buffer, i32::try_from(length).ok()?))
}

fn path_of(process: u32) -> Option<String> {
    path(&open(process, PROCESS_QUERY_LIMITED_INFORMATION)?)
}

/// The process of the desktop and the taskbar.
fn shell() -> Option<u32> {
    // SAFETY: a plain question; without a shell the window is null, which
    // belongs to process 0.
    let process = process_of(unsafe { GetShellWindow() });
    (process != 0).then_some(process)
}

fn family(parents: &Parents) -> Family {
    // Each is asked once, and only those that count.
    let known: RefCell<HashMap<u32, Option<u64>>> = RefCell::default();
    Family::of(std::process::id(), shell(), parents, |process| {
        let mut known = known.borrow_mut();
        *known.entry(process).or_insert_with(|| created(process))
    })
}

pub(super) fn apps() -> Result<Vec<App>, SoundProblem> {
    if !available() {
        return Err(SoundProblem::Unsupported);
    }
    let _com = Com::start();
    sessions::apps()
}

fn class(window: HWND) -> String {
    let mut class = [0; 256];
    // SAFETY: the buffer goes with its length; a dead window gives 0.
    let length = unsafe { GetClassNameW(window, &mut class) };
    written(&class, length)
}

unsafe extern "system" fn note(window: HWND, list: LPARAM) -> BOOL {
    let list: *mut Vec<(String, u32)> =
        std::ptr::with_exposed_provenance_mut(list.0.cast_unsigned());
    // SAFETY: `inside` passes its own list, which nothing else uses until
    // the enumeration returned.
    let list = unsafe { &mut *list };
    list.push((class(window), process_of(window)));
    (list.len() < 1000).into()
}

/// The class and the process of every window in a window.
fn inside(window: HWND) -> Vec<(String, u32)> {
    let mut windows: Vec<(String, u32)> = Vec::new();
    let list = LPARAM((&raw mut windows).expose_provenance().cast_signed());
    // SAFETY: the callback only uses `windows`, which outlives the call.
    let _ = unsafe { EnumChildWindows(Some(window), Some(note), list) };
    windows
}

/// Whose sound to take.
enum Of {
    /// This process and what it started, while it runs.
    Process(u32, Option<Owned>),
    /// All but this app.
    Others,
}

impl Of {
    fn ended(&self) -> bool {
        let Self::Process(_, Some(process)) = self else {
            return false;
        };
        // SAFETY: a live handle; the call does not wait.
        unsafe { WaitForSingleObject(process.0, 0) == WAIT_OBJECT_0 }
    }
}

fn find(target: &Target) -> Result<Of, SoundProblem> {
    let (process, file) = match target {
        Target::Everything => return Ok(Of::Others),
        Target::Window { window, process } => {
            let window = HWND(pointer(*window));
            // SAFETY: a plain question about any value.
            let alive = unsafe { IsWindow(Some(window)) }.as_bool();
            if !alive || process_of(window) != *process {
                return Err(SoundProblem::Gone);
            }
            let player = player(&class(window), *process, || inside(window));
            (player.ok_or(SoundProblem::Gone)?, None)
        }
        Target::App(app) => (app.process, Some(&app.program)),
    };
    let parents = parents()?;
    family(&parents).check(process, &parents)?;
    // A folder window may have a process of its own, which is not the shell's
    // but started what was opened from it.
    if path_of(process).and_then(|p| file_name(&p)).as_deref() == Some("explorer.exe") {
        return Err(SoundProblem::Failed);
    }
    // Held open, its number is not given to another one. An app that runs
    // with higher rights may not be asked: then its end is not noticed.
    let held = open(
        process,
        PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
    );
    if let Some(file) = file {
        let now = held.as_ref().and_then(path).or_else(|| path_of(process));
        let now = now.as_deref().and_then(file_name).unwrap_or_default();
        if now != *file {
            return Err(SoundProblem::Gone);
        }
    }
    Ok(Of::Process(process, held))
}

pub(super) fn run(target: &Target, stop: &Stop, sink: &mut Sink) -> Result<(), SoundProblem> {
    if !available() {
        return Err(SoundProblem::Unsupported);
    }
    let _com = Com::start();
    // Each try looks for the target again: its process may have ended.
    again::run(again::TIMING, stop, sink, |tell| {
        loopback::run(&find(target)?, stop, tell)
    })
}
