//! The list on Windows: a Toolhelp snapshot.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity/win.rs`.

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};

use super::Program;

/// The longest path asked for, in UTF-16 units.
const LONGEST_PATH: usize = 32_768;

/// A handle that is closed with it.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by its maker, is valid and is
        // closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

pub(super) fn programs() -> Option<Vec<Program>> {
    // SAFETY: takes no pointers; the handle is checked below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
        return None;
    }
    let snapshot = Owned(snapshot);
    let mut entry = PROCESSENTRY32W {
        dwSize: u32::try_from(size_of::<PROCESSENTRY32W>()).ok()?,
        ..Default::default()
    };
    let mut path = vec![0u16; LONGEST_PATH];
    let mut found = Vec::new();
    // SAFETY: the snapshot is open and `entry` is a writable entry that
    // says its own size.
    let mut more = unsafe { Process32FirstW(snapshot.0, &raw mut entry) } != 0;
    while more {
        // 0 is the system's idle process.
        if entry.th32ProcessID != 0 {
            found.push(program(&entry, &mut path));
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.0, &raw mut entry) } != 0;
    }
    Some(found)
}

fn program(entry: &PROCESSENTRY32W, path: &mut [u16]) -> Program {
    let end = (entry.szExeFile.iter().position(|c| *c == 0)).unwrap_or(entry.szExeFile.len());
    let name = String::from_utf16_lossy(entry.szExeFile.get(..end).unwrap_or_default());
    // SAFETY: takes no pointers; the handle is checked below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID) };
    let process = (!process.is_null()).then(|| Owned(process));
    Program {
        paths: vec![
            process
                .as_ref()
                .and_then(|p| full_path(p, path))
                .unwrap_or(name),
        ],
        command: String::new(),
        started_at_ms: process.as_ref().and_then(started),
    }
}

fn full_path(process: &Owned, path: &mut [u16]) -> Option<String> {
    let mut len = u32::try_from(path.len()).ok()?;
    // SAFETY: the process is open and `path` holds `len` units.
    let ok = unsafe { QueryFullProcessImageNameW(process.0, 0, path.as_mut_ptr(), &raw mut len) };
    if ok == 0 {
        return None;
    }
    path.get(..usize::try_from(len).ok()?)
        .map(String::from_utf16_lossy)
}

fn started(process: &Owned) -> Option<u64> {
    let mut created = FILETIME::default();
    let (mut exited, mut kernel, mut user) = (created, created, created);
    // SAFETY: the process is open and the four times are writable.
    let ok = unsafe {
        GetProcessTimes(
            process.0,
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    (ok != 0).then(|| super::filetime_ms(ticks))
}
