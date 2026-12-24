//! Windows: a power request. `powercfg /requests` lists it with its reason.

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Power::{
    POWER_REQUEST_TYPE, PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired,
    PowerRequestSystemRequired, PowerSetRequest,
};
use windows_sys::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
use windows_sys::Win32::System::Threading::{
    POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
};

/// Set together, as Windows wants it for whoever shows video.
const KINDS: [POWER_REQUEST_TYPE; 2] = [PowerRequestDisplayRequired, PowerRequestSystemRequired];

/// The request, which ends with it.
#[derive(Debug)]
pub(super) struct Hold {
    request: HANDLE,
    /// Windows reads it as long as the request lives.
    _reason: Vec<u16>,
}

// SAFETY: a power request belongs to the process, not to a thread.
unsafe impl Send for Hold {}

pub(super) async fn ask(_app: &str, reason: &str) -> Option<Hold> {
    hold(reason)
        .inspect_err(|error| {
            tracing::info!(target: "owncord_platform", %error, "the display is not kept on");
        })
        .ok()
}

fn hold(reason: &str) -> std::io::Result<Hold> {
    let mut reason: Vec<u16> = reason.encode_utf16().chain([0]).collect();
    let context = REASON_CONTEXT {
        Version: POWER_REQUEST_CONTEXT_VERSION,
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        Reason: REASON_CONTEXT_0 {
            SimpleReasonString: reason.as_mut_ptr(),
        },
    };
    // SAFETY: the context is valid for the call, and its null-terminated text
    // lives as long as the request (`Hold`).
    let request = unsafe { PowerCreateRequest(&raw const context) };
    if request.is_null() || request == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    let hold = Hold {
        request,
        _reason: reason,
    };
    for kind in KINDS {
        // SAFETY: a request that was just made.
        if unsafe { PowerSetRequest(hold.request, kind) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(hold)
}

impl Drop for Hold {
    fn drop(&mut self) {
        for kind in KINDS {
            // SAFETY: our own request; one that was not set is refused.
            unsafe { PowerClearRequest(self.request, kind) };
        }
        // SAFETY: our own handle, closed once.
        unsafe { CloseHandle(self.request) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_takes_the_request() {
        assert!(hold("Test").is_ok());
    }
}
