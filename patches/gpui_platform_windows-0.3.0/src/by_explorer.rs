// Modified for OwnCord-GPUI: this file is ours (patches/README.md).
//! Opens links and files through Explorer, so that what starts is no child of
//! this process.

use std::{ffi::OsStr, os::windows::ffi::OsStrExt as _};

use windows::{
    Win32::{
        System::{Com::*, Variant::VARIANT},
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::*,
};

struct Uninitialize;

impl Drop for Uninitialize {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Has Explorer open `target`. A browser or a player that this process starts
/// is its child, and the sound of our own processes is left out of what the
/// user shares in a call. An error means that nothing was opened, as without
/// an Explorer.
pub(crate) fn open_by_explorer(target: &OsStr) -> Result<()> {
    // The thread is one of a pool and has no COM. One that has it in another
    // mode will do too.
    let started =
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let _com = started.is_ok().then_some(Uninitialize);
    ask(target)
}

/// Explorer takes a link with a user name in it, and then shows an error
/// instead of the page.
pub(crate) fn names_a_user(target: &OsStr) -> bool {
    let target = target.to_string_lossy();
    target.split_once("://").is_some_and(|(_, rest)| {
        let host = rest.split(['/', '\\', '?', '#']).next();
        host.is_some_and(|host| host.contains('@'))
    })
}

/// Over the view of the desktop, which lies in Explorer's process. After
/// `ShellExecuteByExplorer` in Firefox (`widget/windows/ShellHeaderOnlyUtils.h`).
fn ask(target: &OsStr) -> Result<()> {
    let windows: IShellWindows = unsafe {
        CoCreateInstance(
            &ShellWindows,
            None,
            CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER,
        )?
    };
    let mut window = 0;
    let desktop = unsafe {
        windows.FindWindowSW(
            &VARIANT::from(CSIDL_DESKTOP as i32),
            &VARIANT::default(),
            SWC_DESKTOP,
            &mut window,
            SWFO_NEEDDISPATCH,
        )?
    };
    let services: IServiceProvider = desktop.cast()?;
    let browser: IShellBrowser = unsafe { services.QueryService(&SID_STopLevelBrowser)? };
    let view = unsafe { browser.QueryActiveShellView()? };
    let folder: IDispatch = unsafe { view.GetItemObject(SVGIO_BACKGROUND)? };
    let folder: IShellFolderViewDual = folder.cast()?;
    let shell: IShellDispatch2 = unsafe { folder.Application()? }.cast()?;

    // Otherwise the program opens behind our window. Refused when ours is not
    // in front any more.
    if let Err(error) = unsafe { CoAllowSetForegroundWindow(&shell, None) } {
        log::debug!("the opened program may stay in the background: {error}");
    }
    let target: Vec<u16> = target.encode_wide().collect();
    let none = VARIANT::default();
    unsafe {
        shell.ShellExecute(
            &BSTR::from_wide(&target),
            &none,
            &none,
            &VARIANT::from("open"),
            &VARIANT::from(SW_SHOWNORMAL.0),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_with_a_user_name_in_it_is_told_apart() {
        for link in ["https://me@example.org/a", "https://me:key@example.org"] {
            assert!(names_a_user(OsStr::new(link)), "{link}");
        }
        for target in [
            "https://example.org/@me?mail=me@example.org",
            "https://example.org#me@here",
            "mailto:me@example.org",
            "ms-settings:notifications",
            "C:\\Users\\me@home\\picture.png",
        ] {
            assert!(!names_a_user(OsStr::new(target)), "{target}");
        }
    }
}
