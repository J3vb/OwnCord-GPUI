//! Systems without a capture of their own yet.

use std::sync::Arc;
use std::thread::JoinHandle;

use super::{Event, Link, Request, ScreenProblem, Source};

pub(super) fn sources() -> Result<Vec<Source>, ScreenProblem> {
    Err(ScreenProblem::Unsupported)
}

pub(super) fn spawn(
    _request: Request,
    _link: Arc<Link>,
    _sink: Box<dyn FnMut(Event) + Send>,
) -> Result<JoinHandle<()>, ScreenProblem> {
    Err(ScreenProblem::Unsupported)
}
