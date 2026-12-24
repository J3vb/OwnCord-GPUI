//! The Windows side: the memory in use and the message box.

pub(super) fn memory_bytes() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS>()).ok()?;
    counters.cb = size;
    // SAFETY: returns a pseudo handle that needs no closing.
    let me = unsafe { GetCurrentProcess() };
    // SAFETY: counters is a live, writable PROCESS_MEMORY_COUNTERS and size
    // is its size.
    let ok = unsafe { GetProcessMemoryInfo(me, &raw mut counters, size) };
    (ok != 0)
        .then(|| u64::try_from(counters.PagefileUsage).ok())
        .flatten()
}

/// Shows `text` under `title` in a plain system message and waits until it
/// is closed. For the moments when the app has no window of its own.
pub fn show_message(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };

    let wide = |s: &str| -> Vec<u16> {
        s.encode_utf16()
            .filter(|c| *c != 0)
            .chain(std::iter::once(0))
            .collect()
    };
    let (title, text) = (wide(title), wide(text));
    // SAFETY: both strings end in a zero and live until the call returns;
    // no owner window is given.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}
