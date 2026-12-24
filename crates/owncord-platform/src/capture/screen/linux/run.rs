//! The share's thread on Linux: takes the newest picture when one is due and
//! hands it on. It starts again by itself when the capture fails.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Pictures, Shown, portal, x11};
use crate::screen::pace::{Due, Pace};
use crate::screen::rules::{Sizes, Tries};
use crate::screen::{
    Event, Link, Output, Picture, Pixels, Request, ScreenProblem, Sink, Size, SourceId, Started,
};

/// The longest sleep, so that the owner sees the thread is alive.
pub(super) const NAP: Duration = Duration::from_millis(250);
/// Between a failure and the next try.
const BREATH: Duration = Duration::from_millis(500);

pub(super) fn run(mut request: Request, link: &Arc<Link>, mut sink: Sink) {
    if let Err(problem) = share(&mut request, link, &mut sink) {
        sink(Event::Ended(problem));
    }
}

/// Captures until the owner ends it.
fn share(request: &mut Request, link: &Arc<Link>, sink: &mut Sink) -> Result<(), ScreenProblem> {
    link.alive();
    if request.output == Output::Video {
        return Err(ScreenProblem::NoEncoder);
    }
    // The user is asked once: another try goes on with what they picked.
    let mut cast = None;
    if matches!(request.source, SourceId::Portal { .. }) {
        let Some(picked) = portal::ask(request.cursor, link)? else {
            return Ok(()); // The owner ended it before the user answered.
        };
        let window = picked.window;
        sink(Event::Picked { window });
        cast = Some(picked);
    }
    let mut tries = Tries::default();
    loop {
        let fps = request.shape.fps;
        let pictures: Result<Box<dyn Pictures + '_>, _> = match &cast {
            Some(cast) => cast.play(fps, link).map(|p| Box::new(p) as _),
            None => {
                x11::Capture::start(request.source, request.cursor, fps).map(|p| Box::new(p) as _)
            }
        };
        let end = pictures.and_then(|mut pictures| session(&mut *pictures, request, link, sink));
        let Err(problem) = end else {
            return Ok(());
        };
        tracing::info!(target: "owncord_platform", %problem, "the screen share stopped");
        let over = matches!(problem, ScreenProblem::Unsupported | ScreenProblem::Gone);
        if over || !tries.again(problem, Instant::now()) {
            return Err(problem);
        }
        let until = Instant::now() + BREATH;
        while Instant::now() < until {
            link.alive();
            link.bell.wait(NAP);
            if link.stopped() {
                return Ok(());
            }
        }
    }
}

fn session(
    pictures: &mut dyn Pictures,
    request: &mut Request,
    link: &Arc<Link>,
    sink: &mut Sink,
) -> Result<(), ScreenProblem> {
    let mut pace = Pace::new(request.shape.fps);
    let mut sizes = Sizes::new(request.shape.max);
    let mut told: Option<Size> = None;
    let mut taken = Instant::now();
    loop {
        link.alive();
        let wishes = link.take();
        if wishes.stop {
            return Ok(());
        }
        if let Some(shape) = wishes.shape {
            let old = std::mem::replace(&mut request.shape, shape);
            sizes.set_max(shape.max);
            if shape.fps != old.fps {
                pace.set_fps(shape.fps);
                pictures.set_fps(shape.fps)?;
            }
        }
        if let Some(cursor) = wishes.cursor {
            request.cursor = cursor;
            pictures.set_cursor(cursor);
        }
        pace.set_rest(wishes.rest);
        if wishes.key {
            pace.key();
        }
        if pictures.changed()? {
            pace.fresh();
        }
        let now = Instant::now();
        if let Due::Picture { repeat, .. } = pace.due(now, true) {
            if !repeat && pictures.take()? {
                taken = now;
            }
            // Nothing to show of a window that was made as small as that.
            let large = |s: &Shown<'_>| s.size.width > 1 && s.size.height > 1;
            if let Some(shown) = pictures.shown().filter(large) {
                let size = sizes.of(shown.size, now);
                if told != Some(size) {
                    told = Some(size);
                    sink(Event::Started(Started {
                        card: pictures.from().into(),
                        encoder: None,
                        duplication: false,
                        priority: false,
                        source: shown.size,
                        size,
                    }));
                }
                sink(Event::Picture(Picture {
                    pixels: Pixels::Bgra {
                        bgra: shown.bgra,
                        stride: shown.stride,
                        size: shown.size,
                    },
                    size,
                    at: taken,
                    repeat,
                }));
            }
        }
        let most = pictures.patience().min(NAP);
        link.bell.wait(pace.wait(Instant::now()).min(most));
    }
}
