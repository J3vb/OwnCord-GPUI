//! A call on the tokio runtime that answers with a `Result`.

use std::future::Future;

use gpui::{App, Task};

use crate::spawn_tokio;

/// Runs `call` on tokio and gives its answer on a GPUI task. Dropping the task
/// ends the call.
///
/// `lost` is the answer when none came: the runtime ended first, there is
/// none, or the call panicked. [`spawn_tokio`] is for a caller that has to
/// tell that from an error of the call.
pub fn ask<T, E>(
    cx: &App,
    lost: E,
    call: impl Future<Output = Result<T, E>> + Send + 'static,
) -> Task<Result<T, E>>
where
    T: Send + 'static,
    E: Send + 'static,
{
    let answer = spawn_tokio(cx, call);
    cx.background_executor()
        .spawn(async move { answer.await.unwrap_or(Err(lost)) })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui::TestAppContext;

    use super::*;
    use crate::{RuntimeSlot, Tokio};

    #[derive(Debug, PartialEq)]
    enum Failed {
        Refused,
        Lost,
    }

    fn start_runtime(cx: &mut TestAppContext) {
        // Real runtime threads wake test tasks: allowed once parking is.
        cx.executor().allow_parking();
        cx.update(|cx| Tokio::init(cx, RuntimeSlot::build().unwrap()));
    }

    #[gpui::test]
    async fn the_answer_of_the_call_comes_back(cx: &mut TestAppContext) {
        start_runtime(cx);
        let got = cx.update(|cx| {
            ask(cx, Failed::Lost, async {
                // Needs the runtime's timer.
                tokio::time::sleep(Duration::from_millis(1)).await;
                Ok(7)
            })
        });
        assert_eq!(got.await, Ok(7));
        let refused =
            cx.update(|cx| ask(cx, Failed::Lost, async { Err::<(), _>(Failed::Refused) }));
        assert_eq!(refused.await, Err(Failed::Refused));
    }

    #[gpui::test]
    async fn a_runtime_that_ends_first_answers_lost(cx: &mut TestAppContext) {
        start_runtime(cx);
        let asked = cx.update(|cx| {
            ask(
                cx,
                Failed::Lost,
                std::future::pending::<Result<(), Failed>>(),
            )
        });
        cx.run_until_parked();
        assert!(!asked.is_ready());
        cx.update(|cx| Tokio::shutdown(cx, Duration::from_secs(5)));
        assert_eq!(asked.await, Err(Failed::Lost));

        // There is none any more.
        let asked = cx.update(|cx| ask(cx, Failed::Lost, async { Ok(()) }));
        assert_eq!(asked.await, Err(Failed::Lost));
    }
}
