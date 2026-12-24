//! What becomes of a clip while nobody touches it: its card redraws while it
//! plays; once it is still its output closes, and later its sound leaves the
//! memory.

use std::sync::Arc;
use std::time::Duration;

use gpui::Context;
use owncord_client::clips::Playhead;

use super::{ClipKey, ClipPlayer, Current, IDLE_CLOSE, Now, REST_AFTER, place};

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
        let Current { now, .. } = self.current.as_mut()?;
        let Now::Active {
            clip, head, stream, ..
        } = now
        else {
            return None;
        };
        if stream.as_ref().is_some_and(|s| s.failed()) {
            self.output_failed(cx);
            return None;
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
        let (head, length) = (Arc::clone(head), clip.duration());
        *now = Now::Resting(Rest { head, length });
        None
    }

    /// The device of the playing clip failed. Not [`Self::stop`]: that would
    /// drop the task this runs in.
    fn output_failed(&mut self, cx: &mut Context<Self>) {
        let Some(Current {
            key,
            now: Now::Active { head, .. },
            ..
        }) = self.current.take()
        else {
            return;
        };
        head.pause();
        if let Some(mark) = self.marks.get_mut(&key) {
            mark.at = place(&head);
        }
        self.failed.insert(key, None);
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

    /// Where the clip `key` goes on from when it is loaded again.
    pub(super) fn rest(&self, key: &ClipKey) -> Option<Rest> {
        match &self.current {
            Some(Current { key: k, now, .. }) if k == key => match now {
                Now::Resting(rest) => Some(rest.clone()),
                Now::Loading { rest, .. } => rest.clone(),
                Now::Active { .. } => None,
            },
            _ => self.failed.get(key).cloned().flatten(),
        }
    }
}
