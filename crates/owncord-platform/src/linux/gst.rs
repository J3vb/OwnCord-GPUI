//! Starting GStreamer, which cameras and shared screens use on Linux.

use std::sync::Once;

use gstreamer as gst;

/// Starts GStreamer, once, without the trap that ends the process with
/// `exit(-1)` when a plugin faults while it loads: that leaves no crash
/// record. The trap can only be set before the first start.
pub(crate) fn start() -> Result<(), gst::glib::Error> {
    static TRAP_OFF: Once = Once::new();
    TRAP_OFF.call_once(|| {
        // SAFETY: reads GStreamer's own flag; callable at any time.
        let started = unsafe { gst::ffi::gst_is_initialized() };
        if started == gst::glib::ffi::GFALSE {
            gst::segtrap_set_enabled(false);
        }
    });
    gst::init()
}
