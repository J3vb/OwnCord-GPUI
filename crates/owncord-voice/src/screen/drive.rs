//! Keeps the graphics card's encoder at what the call asks: [`Control`]
//! decides, this asks and tells.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use owncord_platform::screen::Encoded;
use owncord_voice_api::ScreenShare;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior};

use super::RunningScreen;
use super::control::{Control, Held, Wanted};
use super::rates::shape;
use crate::outlets::Outlets;

/// How often the call is asked: its asks come up shortly after a picture
/// went in, and stay until they are taken.
const ASK_EVERY: Duration = Duration::from_millis(16);

/// The rules, shared with the capture's thread, which counts what it made.
pub(super) struct Rules(Mutex<Control>);

impl Rules {
    pub(super) fn new(share: &ScreenShare) -> Self {
        let wanted = wanted(share, u32::MAX);
        Self(Mutex::new(Control::new(wanted, Instant::now())))
    }

    fn now(&self) -> MutexGuard<'_, Control> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The encoder made this.
    pub(super) fn sent(&self, picture: &Encoded) {
        let Encoded {
            bytes,
            key,
            size,
            skipped,
            ..
        } = picture;
        self.now().sent(bytes.len(), *key, *size, *skipped);
    }
}

fn wanted(share: &ScreenShare, most: u32) -> Wanted {
    let shape = shape(share);
    Wanted {
        mode: share.mode,
        shape,
        most: most.min(shape.bitrate),
    }
}

/// A running encoder, told what the call asks until this is dropped.
pub(super) struct Drive {
    rules: Arc<Rules>,
    running: Arc<dyn RunningScreen>,
    asks: JoinHandle<()>,
    share: ScreenShare,
    /// The most to send, in bit/s.
    most: u32,
    rests: bool,
    preview: bool,
}

impl Drop for Drive {
    fn drop(&mut self) {
        self.asks.abort();
    }
}

impl Drive {
    pub(super) fn new(
        share: ScreenShare,
        rules: Arc<Rules>,
        running: Arc<dyn RunningScreen>,
        outlets: Arc<Outlets>,
    ) -> Self {
        // The capture ends with its owner, not with this task.
        let (control, encoder) = (rules.clone(), Arc::downgrade(&running));
        let asks = tokio::spawn(async move {
            let mut tick = tokio::time::interval(ASK_EVERY);
            tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                let asks = outlets.asks();
                let orders = control.now().next(asks, Instant::now());
                let Some(encoder) = encoder.upgrade() else {
                    return;
                };
                if let Some(shape) = orders.shape {
                    encoder.set_shape(shape);
                }
                if orders.keyframe {
                    encoder.keyframe();
                }
            }
        });
        Self {
            rules,
            running,
            asks,
            share,
            most: u32::MAX,
            rests: false,
            preview: false,
        }
    }

    /// Goes on with the size, rate and mode of `share`.
    pub(super) fn follow(&mut self, share: ScreenShare) {
        self.share = share;
        self.want();
    }

    /// Sends at most this, in bit/s.
    pub(super) fn allow(&mut self, most: u64) {
        self.most = u32::try_from(most).unwrap_or(u32::MAX);
        self.want();
    }

    fn want(&self) {
        let wanted = wanted(&self.share, self.most);
        self.rules.now().want(wanted, Instant::now());
    }

    /// The call takes its pictures anew.
    pub(super) fn begin_again(&self) {
        self.rules.now().begin_again(Instant::now());
    }

    pub(super) fn rest(&mut self, rests: bool) {
        if self.rests != rests {
            self.rests = rests;
            self.rules.now().rest(rests, Instant::now());
            self.running.rest(rests);
        }
    }

    pub(super) fn preview(&mut self, wanted: bool) {
        if self.preview != wanted {
            self.preview = wanted;
            self.running.preview(wanted);
        }
    }

    pub(super) fn held(&self) -> Option<Held> {
        self.rules.now().held()
    }
}
