//! The screens and windows of this computer, captured for the call.
//!
//! Sizes and rates follow the current client (J3vb/OwnCord
//! `Client/src/lib/voice/{videoPresets,videoShareModes,shareFps}.ts`,
//! AGPL-3.0).

mod capture;
mod control;
mod drive;
mod picture;
mod rates;

use std::time::Duration;

use owncord_platform::screen as system;
pub use owncord_platform::screen::{
    Encoded, Event, Method, Output, Picture, Pixels, Request, ScreenProblem, Shape, Size, SourceId,
    Started, name_app,
};
use owncord_voice_api::{
    PictureSize, ScreenPreview, ScreenShareProblem, ScreenSource, ShareableScreen,
};

pub(crate) use capture::{CaptureState, ScreenCapture};
pub(crate) use control::{Asks, Held};
use rates::source_id;
pub(crate) use rates::{bitrate, rate};

/// What a running capture tells; called on its thread.
pub type Tell = Box<dyn FnMut(Event<'_>) + Send>;

/// Where the pictures of screens come from.
pub trait Screens: Send + Sync + 'static {
    /// The source that opens the system's own dialog, where that one picks or
    /// is `wanted` and there is one.
    fn desktop_picks(&self, _wanted: bool) -> Option<ScreenSource> {
        None
    }

    /// The screens, then the windows from front to back, without this app's
    /// own. Waits for the system.
    ///
    /// # Errors
    ///
    /// Why there is no list.
    fn list(&self) -> Result<Vec<ShareableScreen>, ScreenProblem>;

    /// Small pictures of `sources`, as
    /// [`VoiceEngine::screen_previews`](owncord_voice_api::VoiceEngine::screen_previews)
    /// gives them.
    ///
    /// # Errors
    ///
    /// When there are none at all.
    fn previews(
        &self,
        _sources: &[ScreenSource],
        _at_least: PictureSize,
        _each: &mut dyn FnMut(usize, ScreenPreview) -> bool,
        _wanted: &dyn Fn() -> bool,
    ) -> Result<(), ScreenProblem> {
        Err(ScreenProblem::Unsupported)
    }

    /// Whether the user sees on their screen that those are taken.
    fn previews_show(&self) -> bool {
        false
    }

    /// Whether [`Output::Video`] can be asked for. A graphics card without an
    /// encoder says so when it is.
    fn makes_video(&self) -> bool {
        false
    }

    /// Starts a capture on a thread of its own; dropping what this gives
    /// ends it soon, without waiting.
    ///
    /// # Errors
    ///
    /// Why it did not start.
    fn start(&self, request: Request, tell: Tell) -> Result<Box<dyn RunningScreen>, ScreenProblem>;
}

/// A capture that runs.
pub trait RunningScreen: Send + Sync {
    /// Changes the size and rate from the next picture on.
    fn set_shape(&self, shape: Shape);
    /// Shows the mouse pointer from now on, or no more, where the system can
    /// still change that.
    fn set_cursor(&self, cursor: bool);
    /// How long its thread has given no sign of life.
    fn silent_for(&self) -> Duration;
    /// Makes the next picture of [`Output::Video`] a keyframe, at once.
    fn keyframe(&self) {}
    /// Makes only a few of those while nobody watches.
    fn rest(&self, _rests: bool) {}
    /// Gives small pictures beside those, for the user's own tile.
    fn preview(&self, _wanted: bool) {}
}

/// The screens the operating system knows.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemScreens;

impl Screens for SystemScreens {
    fn desktop_picks(&self, wanted: bool) -> Option<ScreenSource> {
        system::desktop_picks(wanted).map(source_of)
    }

    fn list(&self) -> Result<Vec<ShareableScreen>, ScreenProblem> {
        Ok(system::sources()?.into_iter().map(shareable).collect())
    }

    fn previews(
        &self,
        sources: &[ScreenSource],
        at_least: PictureSize,
        each: &mut dyn FnMut(usize, ScreenPreview) -> bool,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(), ScreenProblem> {
        // One this crate has no name for leaves its place empty.
        let (places, ids): (Vec<_>, Vec<_>) = sources
            .iter()
            .enumerate()
            .filter_map(|(place, source)| Some((place, source_id(*source)?)))
            .unzip();
        let at_least = Size {
            width: at_least.width,
            height: at_least.height,
        };
        let mut each = |index: usize, preview: system::Preview| {
            let size = PictureSize {
                width: preview.size.width,
                height: preview.size.height,
            };
            let preview = ScreenPreview {
                size,
                bgra: preview.bgra,
            };
            places.get(index).is_none_or(|place| each(*place, preview))
        };
        system::previews(&ids, at_least, &mut each, wanted)
    }

    fn previews_show(&self) -> bool {
        system::previews_show()
    }

    fn makes_video(&self) -> bool {
        system::makes_video()
    }

    fn start(&self, request: Request, tell: Tell) -> Result<Box<dyn RunningScreen>, ScreenProblem> {
        let share = system::Share::start(request, tell)?;
        Ok(Box::new(share))
    }
}

impl RunningScreen for system::Share {
    fn set_shape(&self, shape: Shape) {
        Self::set_shape(self, shape);
    }

    fn set_cursor(&self, cursor: bool) {
        Self::set_cursor(self, cursor);
    }

    fn silent_for(&self) -> Duration {
        Self::silent_for(self)
    }

    fn keyframe(&self) {
        Self::keyframe(self);
    }

    fn rest(&self, rests: bool) {
        Self::rest(self, rests);
    }

    fn preview(&self, wanted: bool) {
        Self::preview(self, wanted);
    }
}

fn source_of(id: SourceId) -> ScreenSource {
    match id {
        SourceId::Screen { monitor } => ScreenSource::Screen { monitor },
        SourceId::Window { window, process } => ScreenSource::Window { window, process },
        SourceId::Portal { ask } => ScreenSource::Desktop { ask },
    }
}

fn shareable(source: system::Source) -> ShareableScreen {
    ShareableScreen {
        source: source_of(source.id),
        title: source.title.into(),
        number: source.number,
        size: PictureSize {
            width: source.size.width,
            height: source.size.height,
        },
        refresh: source.refresh,
    }
}

/// A user's words for `problem`.
pub(crate) fn problem(problem: ScreenProblem) -> ScreenShareProblem {
    match problem {
        ScreenProblem::Unsupported => ScreenShareProblem::Unsupported,
        ScreenProblem::NoPipeWirePart => ScreenShareProblem::NoPipeWirePart,
        ScreenProblem::Gone => ScreenShareProblem::Gone,
        ScreenProblem::Declined => ScreenShareProblem::Declined,
        _ => ScreenShareProblem::Failed,
    }
}
