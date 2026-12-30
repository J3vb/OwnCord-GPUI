//! Systems without a capture of their own yet.

use std::sync::Arc;
use std::thread::JoinHandle;

use super::{Link, Preview, Request, ScreenProblem, Sink, Size, Source, SourceId};
use crate::taskbar::NativeWindow;

pub(super) fn desktop_picks(_wanted: bool) -> Option<SourceId> {
    None
}

pub(super) fn sources() -> Result<Vec<Source>, ScreenProblem> {
    Err(ScreenProblem::Unsupported)
}

pub(super) fn window_is_on(_window: NativeWindow, _monitor: u64) -> bool {
    false
}

pub(super) fn previews(
    _sources: &[SourceId],
    _at_least: Size,
    _each: &mut dyn FnMut(usize, Preview) -> bool,
    _wanted: &dyn Fn() -> bool,
) -> Result<(), ScreenProblem> {
    Err(ScreenProblem::Unsupported)
}

pub(super) fn previews_show() -> bool {
    false
}

pub(super) fn spawn(
    _request: Request,
    _link: Arc<Link>,
    _sink: Sink,
) -> Result<JoinHandle<()>, ScreenProblem> {
    Err(ScreenProblem::Unsupported)
}
