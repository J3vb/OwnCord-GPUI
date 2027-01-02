//! Which of the two ways to capture gives the pictures of a share.

use std::sync::Arc;

use super::capture::{BUFFERS, Capture, Grab};
use super::duplication::Duplication;
use super::gpu::Gpu;
use super::picker::Picked;
use crate::screen::rules::reason;
use crate::screen::{Link, Method, Request, ScreenProblem, Size, SourceId};

/// Where the pictures come from.
pub(super) enum Pictures {
    Capture(Capture),
    Duplication(Duplication),
}

impl Pictures {
    pub(super) fn start(
        request: &Request,
        picked: Option<&Picked>,
        gpu: &Arc<Gpu>,
        link: &Arc<Link>,
        duplicated: bool,
    ) -> Result<Self, ScreenProblem> {
        let screen = matches!(request.source, SourceId::Screen { .. });
        let item = picked.map(|p| &p.item);
        match (request.method, screen) {
            (Method::Duplication, false) => Err(ScreenProblem::Unsupported),
            (Method::Duplication, true) => Duplication::start(gpu, link).map(Self::Duplication),
            (Method::Auto, _) => match Capture::start(request, item, gpu, link, BUFFERS) {
                Ok(capture) => Ok(Self::Capture(capture)),
                Err(problem) if !screen || problem == ScreenProblem::Gone => Err(problem),
                Err(problem) => Duplication::start(gpu, link)
                    .map(Self::Duplication)
                    .map_err(|other| reason(problem, other, duplicated)),
            },
        }
    }

    pub(super) fn newest(&mut self) -> Result<Option<Grab>, ScreenProblem> {
        match self {
            Self::Capture(capture) => capture.newest(),
            Self::Duplication(duplication) => duplication.newest(),
        }
    }

    pub(super) fn size(&self) -> Size {
        match self {
            Self::Capture(capture) => capture.size(),
            Self::Duplication(duplication) => duplication.size(),
        }
    }
}
