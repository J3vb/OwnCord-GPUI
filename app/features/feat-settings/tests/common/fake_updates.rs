//! An updater that answers with what the test gave it.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{App, Task};
use owncord_client::updater::{Offer, UpdateError, Verdict};
use owncord_services::updates::{Ready, UpdateHost};

#[derive(Default)]
pub struct Host {
    pub checks: RefCell<VecDeque<Result<Verdict, UpdateError>>>,
    /// Downloads fail with this; without it they go on for ever.
    pub fails: Cell<Option<UpdateError>>,
}

impl UpdateHost for Host {
    fn check(&self, _: bool, cx: &mut App) -> Task<Result<Verdict, UpdateError>> {
        let next = self.checks.borrow_mut().pop_front();
        next.map_or_else(
            || cx.spawn(async |_| std::future::pending().await),
            Task::ready,
        )
    }

    fn download(
        &self,
        _: Offer,
        progress: Arc<AtomicU64>,
        cx: &mut App,
    ) -> Task<Result<Box<dyn Ready>, UpdateError>> {
        progress.store(12_400_000, Ordering::Relaxed);
        match self.fails.take() {
            Some(e) => Task::ready(Err(e)),
            None => cx.spawn(async |_| std::future::pending().await),
        }
    }

    fn may_quit(&self, _: &mut App) -> bool {
        true
    }

    fn restart(&self, _: &mut App) {}
}
