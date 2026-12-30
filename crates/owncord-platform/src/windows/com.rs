//! COM and a few Win32 basics that several adapters need.

use std::ffi::c_void;
use std::sync::Once;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoIncrementMTAUsage, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

/// COM on this thread, for as long as this lives.
pub(crate) struct Com {
    /// It stays on its thread.
    _thread: std::marker::PhantomData<*const ()>,
}

impl Com {
    /// `None` when the thread runs COM in another mode, where it works too.
    pub(crate) fn start() -> Option<Self> {
        static STAYS: Once = Once::new();
        STAYS.call_once(|| {
            // Without it COM ends with the last of these, and frees libraries
            // that the `windows` crate still has pointers into (G-657).
            // SAFETY: a plain call. Never undone: COM stays until the app ends.
            if let Err(error) = unsafe { CoIncrementMTAUsage() } {
                tracing::warn!(target: "owncord_platform", %error, "COM does not stay");
            }
        });
        // SAFETY: a plain call; undone in `Drop` when it succeeded.
        let started = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // Not `then_some`: a `Self` that is not returned would undo a start (G-660).
        started.is_ok().then(|| Self {
            _thread: std::marker::PhantomData,
        })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: matches the successful start on the same thread.
        unsafe { CoUninitialize() };
    }
}

/// A kernel handle this process owns.
pub(crate) struct Owned(pub(crate) HANDLE);

// SAFETY: a kernel handle may be used and closed from any thread.
unsafe impl Send for Owned {}
// SAFETY: as above.
unsafe impl Sync for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: owned by this value and closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// A handle from the number an id carries.
pub(crate) fn pointer(number: u64) -> *mut c_void {
    std::ptr::with_exposed_provenance_mut(usize::try_from(number).unwrap_or(0))
}

/// The process that owns a window; 0 for a dead one.
pub(crate) fn process_of(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: `process` is valid for the call; a dead window gives 0.
    unsafe { GetWindowThreadProcessId(window, Some(&raw mut process)) };
    process
}

/// What a call wrote into `buffer`.
pub(crate) fn written(buffer: &[u16], length: i32) -> String {
    let length = usize::try_from(length).unwrap_or(0);
    String::from_utf16_lossy(buffer.get(..length).unwrap_or(buffer))
}

/// The size of a structure, as Win32 wants it in a field or an argument.
pub(crate) fn size<T>() -> u32 {
    u32::try_from(size_of::<T>()).unwrap_or(0)
}
