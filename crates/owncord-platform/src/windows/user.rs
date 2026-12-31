//! Who a process runs as, and the memory the security APIs give out.

use std::ffi::c_void;
use std::io;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, LocalFree};
use windows_sys::Win32::Security::{
    GetTokenInformation, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser as TokenUserClass,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Largest `TOKEN_USER` buffer accepted, in bytes.
const MAX_TOKEN_USER_BYTES: u32 = 1024;

/// Frees memory the security APIs allocated with `LocalAlloc`.
pub(crate) struct LocalBox(pub(crate) *mut c_void);

impl Drop for LocalBox {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: self.0 was allocated by a security API with
            // LocalAlloc and is freed only here.
            unsafe { LocalFree(self.0) };
        }
    }
}

/// Closes a process token on drop.
struct TokenHandle(HANDLE);

impl Drop for TokenHandle {
    fn drop(&mut self) {
        // SAFETY: self.0 is a token handle opened by OpenProcessToken and
        // closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

impl TokenHandle {
    /// The token of `process`, which the caller keeps open for the call.
    fn of(process: HANDLE) -> io::Result<Self> {
        let mut token: HANDLE = null_mut();
        // SAFETY: OpenProcessToken refuses a handle that is not a process;
        // `token` is a valid out pointer.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(token))
    }
}

/// The user a process runs as: its `TOKEN_USER`, in an 8-byte aligned buffer
/// that owns the SID it points into.
pub(crate) struct TokenUser {
    buf: Vec<u64>,
}

impl TokenUser {
    /// The user this process runs as.
    pub(crate) fn current() -> io::Result<Self> {
        // SAFETY: GetCurrentProcess has no preconditions and returns a
        // pseudo-handle that needs no closing.
        Self::of(unsafe { GetCurrentProcess() })
    }

    /// The user `process` runs as.
    pub(crate) fn of(process: HANDLE) -> io::Result<Self> {
        let token = TokenHandle::of(process)?;
        let mut needed: u32 = 0;
        // SAFETY: a null buffer of length 0 asks for the size only; `needed`
        // is a valid out pointer.
        let ok =
            unsafe { GetTokenInformation(token.0, TokenUserClass, null_mut(), 0, &mut needed) };
        if ok == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != i32::try_from(ERROR_INSUFFICIENT_BUFFER).ok() {
                return Err(err);
            }
        }
        if needed == 0 || needed > MAX_TOKEN_USER_BYTES {
            return Err(io::Error::other("unexpected TOKEN_USER size"));
        }
        let words = usize::try_from(needed.div_ceil(8)).map_err(io::Error::other)?;
        let mut buf = vec![0u64; words];
        // SAFETY: `buf` is writable for at least `needed` bytes and 8-byte
        // aligned, which satisfies TOKEN_USER's alignment.
        let ok = unsafe {
            GetTokenInformation(
                token.0,
                TokenUserClass,
                buf.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { buf })
    }

    /// The user's SID, valid as long as `self`.
    pub(crate) fn sid(&self) -> PSID {
        let user: *const TOKEN_USER = self.buf.as_ptr().cast();
        // SAFETY: GetTokenInformation(TokenUser) filled `buf` with a
        // TOKEN_USER whose SID points inside `buf`, which `self` keeps alive.
        unsafe { (*user).User.Sid }
    }
}
