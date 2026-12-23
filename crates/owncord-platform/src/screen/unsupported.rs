//! Systems without a capture of their own yet.

use std::sync::Arc;
use std::thread::JoinHandle;

use super::{Link, Request, ScreenProblem, Sink, Source};

pub(super) fn sources() -> Result<Vec<Source>, ScreenProblem> {
    Err(ScreenProblem::Unsupported)
}

pub(super) fn spawn(
    _request: Request,
    _link: Arc<Link>,
    _sink: Sink,
) -> Result<JoinHandle<()>, ScreenProblem> {
    Err(ScreenProblem::Unsupported)
}
