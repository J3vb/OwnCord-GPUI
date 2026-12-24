//! The microphone voice messages are recorded with (UI-102). The recording
//! itself is `owncord_client::recorder`; the message boxes hold it. One that
//! was not sent when their window closed waits here for the next window.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, Global};
use owncord_client::recorder::{MicInput, Recorded};
use owncord_client::types::SessionId;
use owncord_viewmodel::DraftKey;

struct Recording {
    input: Arc<dyn MicInput>,
    kept: HashMap<DraftKey, Recorded>,
}

impl Global for Recording {}

/// Lets the message boxes record; without it they have no microphone button.
pub fn init_recording(input: Arc<dyn MicInput>, cx: &mut App) {
    cx.set_global(Recording {
        input,
        kept: HashMap::new(),
    });
}

/// The microphone, once [`init_recording`] ran.
pub fn recording_input(cx: &App) -> Option<Arc<dyn MicInput>> {
    cx.try_global::<Recording>().map(|r| Arc::clone(&r.input))
}

/// Keeps what was recorded for `at` until its message box is there again.
pub fn keep_recording(at: DraftKey, done: Recorded, cx: &mut App) {
    if cx.has_global::<Recording>() {
        cx.global_mut::<Recording>().kept.insert(at, done);
    }
}

/// What waits for the message box of `at`; it is the box's from here on.
pub fn take_recording(at: DraftKey, cx: &mut App) -> Option<Recorded> {
    let waits = cx
        .try_global::<Recording>()
        .is_some_and(|r| r.kept.contains_key(&at));
    waits.then(|| cx.global_mut::<Recording>().kept.remove(&at))?
}

/// What to call when a session ends: what was recorded for it goes. Runs
/// later on the UI thread, so it may be called while the app is borrowed.
pub fn recording_ender(cx: &App) -> impl Fn(SessionId) + use<> {
    let app = cx.to_async();
    move |session| {
        app.spawn(async move |cx| cx.update(|cx| forget(session, cx)))
            .detach();
    }
}

fn forget(session: SessionId, cx: &mut App) {
    if cx.has_global::<Recording>() {
        let kept = &mut cx.global_mut::<Recording>().kept;
        kept.retain(|at, _| at.session != session);
    }
}
