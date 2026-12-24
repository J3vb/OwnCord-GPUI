//! Work on the tokio runtime that has no answer.

use std::future::Future;

use gpui::{App, Task};

use crate::spawn_tokio;

/// Runs `work` on tokio. The task ends with the work, or at once when there
/// is no runtime. Dropping the task ends the work; detach it when nobody
/// waits for it.
pub fn run(cx: &App, work: impl Future<Output = ()> + Send + 'static) -> Task<()> {
    let done = spawn_tokio(cx, work);
    cx.background_executor().spawn(async move {
        // The caller has nothing to do about a runtime that is gone.
        let _ = done.await;
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use gpui::TestAppContext;

    use super::*;
    use crate::{RuntimeSlot, Tokio};

    #[gpui::test]
    async fn the_task_ends_with_the_work(cx: &mut TestAppContext) {
        // Real runtime threads wake test tasks: allowed once parking is.
        cx.executor().allow_parking();
        cx.update(|cx| Tokio::init(cx, RuntimeSlot::build().unwrap()));
        let done = Arc::new(AtomicBool::new(false));
        let set = Arc::clone(&done);
        let task = cx.update(|cx| {
            run(cx, async move {
                // Needs the runtime's timer.
                tokio::time::sleep(Duration::from_millis(1)).await;
                set.store(true, Ordering::SeqCst);
            })
        });
        task.await;
        assert!(done.load(Ordering::SeqCst));
        cx.update(|cx| Tokio::shutdown(cx, Duration::from_secs(5)));
    }

    #[gpui::test]
    async fn without_a_runtime_the_task_ends_at_once(cx: &mut TestAppContext) {
        let task = cx.update(|cx| run(cx, async { panic!("nothing runs it") }));
        task.await;
    }
}
