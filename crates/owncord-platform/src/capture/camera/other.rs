//! Systems without a camera capture of their own yet.

use std::convert::Infallible;
use std::time::Duration;

use super::{CameraDevice, CameraError, CameraFrame, CameraRequest};

pub(super) fn cameras() -> Result<Vec<CameraDevice>, CameraError> {
    Err(CameraError::Unsupported)
}

pub(super) struct Reader(Infallible);

impl Reader {
    pub(super) fn open(_id: &str, _request: &CameraRequest) -> Result<Self, CameraError> {
        Err(CameraError::Unsupported)
    }

    pub(super) fn next(
        &mut self,
        _wait: Duration,
        _take: &mut dyn FnMut(CameraFrame<'_>),
    ) -> Result<bool, CameraError> {
        match self.0 {}
    }
}
