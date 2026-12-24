//! The user's own shared screen in a window that is on that same screen. Each
//! picture that is drawn there changes the screen, which gives the next
//! picture, with a smaller one in it. So an equal picture is not drawn again,
//! and what still moves, as a clock in the window does, comes only a few times
//! a second.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{Context, Task, WeakEntity, Window};

use super::Surface;
use crate::{CallActions, ScreenShares};

/// The least time between two pictures there.
const EVERY: Duration = Duration::from_millis(200);

/// How long the place of the window is taken as known.
const KNOWN: Duration = Duration::from_secs(2);

pub(super) struct OwnScreen {
    actions: Rc<dyn CallActions>,
    shares: WeakEntity<ScreenShares>,
    /// The window is on the shared screen.
    shows_itself: bool,
    /// When that was asked last.
    asked: Option<(Instant, Task<()>)>,
    /// When the last picture was taken.
    taken: Option<Instant>,
}

impl OwnScreen {
    pub(super) fn new(actions: Rc<dyn CallActions>, shares: WeakEntity<ScreenShares>) -> Self {
        Self {
            actions,
            shares,
            shows_itself: false,
            asked: None,
            taken: None,
        }
    }

    /// A picture is taken `now`.
    pub(super) fn took(&mut self, now: Instant) {
        self.taken = Some(now);
    }

    /// How long the next picture waits.
    pub(super) fn wait(&mut self, window: &Window, cx: &mut Context<Surface>) -> Duration {
        let now = cx.background_executor().now();
        if self.asked.as_ref().is_none_or(|a| now - a.0 >= KNOWN) {
            let source = self.shares.read_with(cx, |s, _| s.source()).ok().flatten();
            let asked = source.map(|source| self.actions.window_is_on(window, source, cx));
            let task = cx.spawn(async move |this, cx| {
                let on = match asked {
                    Some(asked) => asked.await,
                    None => false,
                };
                this.update(cx, |s, _| {
                    if let Some(own) = &mut s.own_screen {
                        own.shows_itself = on;
                    }
                })
                .ok();
            });
            self.asked = Some((now, task));
        }
        match self.taken {
            Some(taken) if self.shows_itself => (taken + EVERY).saturating_duration_since(now),
            _ => Duration::ZERO,
        }
    }
}
