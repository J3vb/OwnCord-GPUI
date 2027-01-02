//! The small pictures a user looks at of what they share, beside video. They
//! are extra: when they do not work, the share goes on without.

use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{Error, Result};

use super::capture::Grab;
use super::gpu::{Gpu, Scaler, size_of_texture};
use super::read::{About, Reader};
use crate::screen::rules::fit;
use crate::screen::{Output, Size};

/// The box they fit in, and how many a second there are.
const LARGEST: Size = Size {
    width: 1280,
    height: 720,
};
const FPS: u32 = 15;

/// The small pictures of one share.
#[derive(Default)]
pub(super) struct Preview {
    wanted: bool,
    scaler: Option<Scaler>,
    /// The next one's turn.
    next: Option<Instant>,
    /// The last one shows the newest picture.
    shown: bool,
    broken: bool,
}

impl Preview {
    pub(super) fn want(&mut self, wanted: bool) {
        self.shown &= self.wanted;
        self.wanted = wanted;
    }

    /// The screen changed.
    pub(super) fn fresh(&mut self) {
        self.shown = false;
    }

    /// One is to be made, now or at its turn.
    fn waits(&self) -> bool {
        self.wanted && !self.shown && !self.broken
    }

    /// How long until the next one is due.
    pub(super) fn wait(&self, now: Instant) -> Duration {
        let next = self.next.filter(|_| self.waits());
        next.map_or(Duration::MAX, |next| next.saturating_duration_since(now))
    }

    /// Makes one of `grab` when it is due, and starts reading it with
    /// `reader`.
    pub(super) fn make(
        &mut self,
        gpu: &Arc<Gpu>,
        grab: &Grab,
        reader: &mut Option<Reader>,
        now: Instant,
    ) {
        let room = reader.as_ref().is_none_or(Reader::room);
        if !self.waits() || !room || self.next.is_some_and(|next| next > now) {
            return;
        }
        self.next = Some(now + Duration::from_secs(1) / FPS);
        self.shown = true;
        if let Err(error) = self.scale(gpu, grab, reader) {
            self.give_up(&error);
        }
    }

    /// The share goes on without them.
    pub(super) fn give_up(&mut self, error: &Error) {
        tracing::info!(target: "owncord_platform", %error, "no small pictures for the user");
        self.broken = true;
    }

    fn scale(&mut self, gpu: &Arc<Gpu>, grab: &Grab, reader: &mut Option<Reader>) -> Result<()> {
        let size = fit(grab.content, LARGEST);
        let from = size_of_texture(&grab.texture);
        let mut scaler = match self.scaler.take().filter(|s| s.fits(from, size)) {
            Some(scaler) => scaler,
            None => Scaler::new(gpu, from, size, FPS, Output::Pictures)?,
        };
        let picture = scaler.scale(gpu, &grab.texture, grab.content);
        self.scaler = Some(scaler);
        let Some(picture) = picture? else {
            return Ok(());
        };
        if !reader.as_ref().is_some_and(|r| r.fits(size, true)) {
            *reader = None;
        }
        let about = About {
            size,
            at: grab.at,
            repeat: false,
        };
        reader
            .get_or_insert_with(|| Reader::new(size, true))
            .give(gpu, &picture.texture, about)
    }
}
