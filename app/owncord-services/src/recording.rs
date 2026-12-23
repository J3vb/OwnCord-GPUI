//! The microphone voice messages are recorded with (UI-102). The recording
//! itself is `owncord_client::recorder`; the message boxes hold it.

use std::sync::Arc;

use gpui::{App, Global};
use owncord_client::recorder::MicInput;

struct Recording(Arc<dyn MicInput>);

impl Global for Recording {}

/// Lets the message boxes record; without it they have no microphone button.
pub fn init_recording(input: Arc<dyn MicInput>, cx: &mut App) {
    cx.set_global(Recording(input));
}

/// The microphone, once [`init_recording`] ran.
pub fn recording_input(cx: &App) -> Option<Arc<dyn MicInput>> {
    cx.try_global::<Recording>().map(|r| Arc::clone(&r.0))
}
