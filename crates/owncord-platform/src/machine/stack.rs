//! Which calls a thread is in: numbers that give functions and lines with the
//! symbols kept beside a release (D-365). They say nothing about the user, so
//! they may stand in the log (LOG-1).
//!
//! The standard library's backtrace has the names only, and a release has
//! none of those.

use std::ffi::c_void;
use std::path::Path;

/// The most calls that are given, the innermost first.
const MOST: usize = 32;

/// The calls this thread is in, as `owncord-native+0x1a2b3c libc.so.6+0x29ca7`:
/// the file that has the code, and where in it. The place is inside the call,
/// so `addr2line` and the Windows debugger name the line of the call itself.
#[must_use]
pub fn calls() -> String {
    let mut calls = Vec::with_capacity(MOST);
    backtrace::trace(|frame| {
        // The outermost one has none on some systems.
        if frame.ip().is_null() {
            return false;
        }
        // The address a call returns to is the one after it.
        let at = frame.ip().wrapping_byte_sub(1);
        calls.push(match module(at) {
            Some((name, start)) => format!("{name}+{:#x}", at.addr().wrapping_sub(start)),
            None => "?".to_owned(),
        });
        calls.len() < MOST
    });
    calls.join(" ")
}

/// The name of the file whose code is at `at`, and where in memory it starts.
#[cfg(target_os = "linux")]
fn module(at: *const c_void) -> Option<(String, usize)> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt as _;

    let mut info = libc::Dl_info {
        dli_fname: std::ptr::null(),
        dli_fbase: std::ptr::null_mut(),
        dli_sname: std::ptr::null(),
        dli_saddr: std::ptr::null_mut(),
    };
    // SAFETY: `at` is only compared with what is loaded, and `info` is a live,
    // writable Dl_info.
    let known = unsafe { libc::dladdr(at, &raw mut info) } != 0;
    if !known || info.dli_fname.is_null() {
        return None;
    }
    // SAFETY: the loader's own text, which ends in a zero and stays while the
    // file is loaded; its code is on this thread's stack.
    let path = unsafe { CStr::from_ptr(info.dli_fname) };
    Some((
        file_name(Path::new(OsStr::from_bytes(path.to_bytes())))?,
        info.dli_fbase.addr(),
    ))
}

/// See the Linux one.
#[cfg(windows)]
fn module(at: *const c_void) -> Option<(String, usize)> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt as _;

    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };
    use windows::core::PCWSTR;

    let mut module = HMODULE::default();
    // SAFETY: with FROM_ADDRESS the text is an address that is only compared
    // with what is loaded, and `module` is live and writable.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(at.cast()),
            &raw mut module,
        )
    }
    .ok()?;
    let mut path = [0_u16; 1024];
    // SAFETY: the module has code on this thread's stack, so it stays loaded.
    let length = unsafe { GetModuleFileNameW(Some(module), &mut path) };
    let path = path.get(..usize::try_from(length).ok()?)?;
    Some((
        file_name(Path::new(&OsString::from_wide(path)))?,
        module.0.addr(),
    ))
}

/// Nothing is known elsewhere.
#[cfg(not(any(windows, target_os = "linux")))]
fn module(_: *const c_void) -> Option<(String, usize)> {
    None
}

/// Without its folder, which can be in the user's own.
fn file_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    Some(name.replace(char::is_whitespace, "_"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the symbols at hand, the places name the functions.
    #[test]
    fn a_call_is_a_file_and_a_place_in_it() {
        let calls = calls();
        let me = std::env::current_exe().unwrap();
        let me = me.file_name().unwrap().to_str().unwrap();
        let (_, start) = module(super::calls as *const c_void).unwrap();
        let all: Vec<_> = calls.split(' ').collect();
        assert!((3..=MOST).contains(&all.len()), "{calls}");
        let mut functions = String::new();
        for call in all {
            let (name, place) = call.rsplit_once("+0x").expect(call);
            assert!(!name.contains(['/', '\\']), "no folder: {call}");
            if name == me {
                let place = usize::from_str_radix(place, 16).unwrap();
                let at = std::ptr::without_provenance_mut(start + place);
                backtrace::resolve(at, |symbol| {
                    functions.extend(symbol.name().map(|n| format!("{n}\n")));
                });
            }
        }
        assert!(
            functions.contains("a_call_is_a_file_and_a_place_in_it"),
            "{functions}"
        );
    }

    #[test]
    fn no_more_than_fits_a_line_is_given() {
        fn deep(n: usize) -> String {
            if n == 0 {
                return calls();
            }
            std::hint::black_box(deep(n - 1))
        }
        assert_eq!(deep(100).split(' ').count(), MOST);
    }
}
