//! What becomes of a clip while nobody touches it: its card redraws while it
//! plays; once it is still its output closes, and later its sound leaves the
//! memory.

use std::sync::Arc;
use std::time::Duration;

use gpui::Context;
use owncord_client::clips::Playhead;
use owncord_client::videos::SilentClock;

use super::{ClipKey, ClipPlayer, Current, IDLE_CLOSE, Now, Played, REST_AFTER, place};

/// How often a playing clip's card redraws.
const TICK: Duration = Duration::from_millis(250);

/// What stays of a clip whose sound left the memory.
#[derive(Clone)]
pub struct Rest {
    /// Its place; it does not play.
    pub head: Arc<Playhead>,
    /// The clip's length.
    pub length: Duration,
}

impl ClipPlayer {
    /// Looks after the active clip from now on.
    pub(super) fn tick(&mut self, cx: &mut Context<Self>) {
        let timer = cx.background_executor().clone();
        self.ticker = Some(cx.spawn(async move |this, cx| {
            let (mut still, mut wait) = (Duration::ZERO, TICK);
            loop {
                timer.timer(wait).await;
                match this.update(cx, |p, cx| p.look(&mut still, wait, cx)) {
                    Ok(Some(next)) => wait = next,
                    _ => break,
                }
            }
        }));
    }

    /// Redraws a clip that plays, and marks it failed when its device failed.
    /// One that stood `still` until `waited` ago, and since, lets go of its
    /// output and then of its sound. The time to the next look, if any.
    fn look(
        &mut self,
        still: &mut Duration,
        waited: Duration,
        cx: &mut Context<Self>,
    ) -> Option<Duration> {
        let Current { now, film, .. } = self.current.as_mut()?;
        let Now::Active { what, head, stream } = now else {
            return None;
        };
        if stream.as_ref().is_some_and(|s| s.failed()) {
            match what {
                // Its pictures go on without the device.
                Played::Video(showing) => {
                    *stream = Some(Box::new(SilentClock::start(showing.fill())));
                }
                Played::Clip { .. } => {
                    self.broke(cx);
                    return None;
                }
            }
        }
        if let Some(film) = film {
            film.look(head, waited, cx);
            if matches!(what, Played::Video(showing) if showing.failed()) {
                self.broke(cx);
                return None;
            }
        }
        if head.is_playing() {
            *still = Duration::ZERO;
            cx.notify();
            return Some(TICK);
        }
        // Paused or ended: one redraw shows it, then nothing until the output
        // closes.
        if still.is_zero() {
            cx.notify();
        }
        *still += waited;
        if *still < IDLE_CLOSE {
            return Some(TICK);
        }
        if *still < REST_AFTER {
            *stream = None;
            cx.notify();
            return Some(REST_AFTER - *still);
        }
        let (head, length) = (Arc::clone(head), what.length());
        *now = Now::Resting(Rest { head, length });
        if let Some(film) = film {
            film.rest(cx);
        }
        None
    }

    /// The device of the playing clip failed, or the file of the playing
    /// video. Not [`Self::stop`]: that would drop the task this runs in.
    fn broke(&mut self, cx: &mut Context<Self>) {
        let Some(Current { key, now, film, .. }) = self.current.take() else {
            return;
        };
        let rest = now.rest();
        if let Some(Rest { head, .. }) = &rest {
            head.pause();
            if let Some(mark) = self.marks.get_mut(&key) {
                mark.at = place(head);
            }
        }
        // A video goes on from its place.
        self.failed.insert(key, rest.filter(|_| film.is_some()));
        cx.notify();
    }

    /// Whether the sound of a clip is in memory (for tests and diagnostics).
    pub fn in_memory(&self) -> bool {
        matches!(
            &self.current,
            Some(Current {
                now: Now::Active { .. },
                ..
            })
        )
    }

    /// Whether that is the clip `key`.
    pub(super) fn has_in_memory(&self, key: &ClipKey) -> bool {
        self.in_memory() && self.is_current_clip(key)
    }

    /// Whether `key` is the clip that loads, plays or was paused last.
    pub(super) fn is_current_clip(&self, key: &ClipKey) -> bool {
        self.current.as_ref().is_some_and(|c| c.key == *key)
    }

    /// Where the clip `key` goes on from when it is loaded again.
    pub(super) fn rest(&self, key: &ClipKey) -> Option<Rest> {
        match self.found(key) {
            Some(current) => current.now.rest(),
            None => self.failed.get(key).cloned().flatten(),
        }
    }
}

impl Now {
    /// What stays of it once its sound left the memory.
    pub(super) fn rest(&self) -> Option<Rest> {
        match self {
            Self::Resting(rest) => Some(rest.clone()),
            Self::Loading { rest, .. } => rest.clone(),
            Self::Active { what, head, .. } => Some(Rest {
                head: Arc::clone(head),
                length: what.length(),
            }),
        }
    }
}
