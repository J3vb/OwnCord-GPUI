//! One look at the running programs every 15 seconds, for all who want one:
//! streamer mode (does a streaming program run?) and the shared game. Nothing
//! is looked at while nobody wants it, and what a look saw is handed out and
//! not kept.

use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Global, Task};
use owncord_client::platform::programs::{Program, running_programs};

/// Between two looks.
pub const LOOK_EVERY: Duration = Duration::from_secs(15);

/// What a look saw; `None` when the system cannot list the programs.
pub type Seen = Option<Arc<[Program]>>;

type Look = Rc<dyn Fn(&App) -> Task<Seen>>;
type Answer = Box<dyn Fn(Seen, &mut App) -> Task<()>>;
type Slot = Cell<Option<Task<()>>>;

struct Watcher {
    /// Works out the answer to what a look saw, and tells it.
    answer: Answer,
    answering: Slot,
}

/// Looks go on while one of these is held. Dropping it drops an answer that
/// is still on its way too.
pub struct ProgramWatch {
    _watcher: Rc<Watcher>,
    _looking: Rc<Slot>,
}

struct Programs {
    look: Look,
    watchers: Vec<Weak<Watcher>>,
    /// The watches hold it: the last one to go ends the looking.
    looking: Weak<Slot>,
}

impl Default for Programs {
    fn default() -> Self {
        let look: Look = Rc::new(|cx| {
            cx.background_executor()
                .spawn(async { running_programs().map(Arc::from) })
        });
        Self {
            look,
            watchers: Vec::new(),
            looking: Weak::new(),
        }
    }
}

impl Global for Programs {}

/// Calls `answer` with what each look saw, the first one now: whoever wants
/// it already gets that one too, and the 15 seconds start again for all.
pub fn watch_programs(
    answer: impl Fn(Seen, &mut App) -> Task<()> + 'static,
    cx: &mut App,
) -> ProgramWatch {
    let watcher = Rc::new(Watcher {
        answer: Box::new(answer),
        answering: Slot::default(),
    });
    let programs = cx.default_global::<Programs>();
    programs.watchers.retain(|w| w.strong_count() > 0);
    programs.watchers.push(Rc::downgrade(&watcher));
    let looking = programs.looking.upgrade().unwrap_or_default();
    programs.looking = Rc::downgrade(&looking);
    looking.set(Some(keep_looking(cx)));
    ProgramWatch {
        _watcher: watcher,
        _looking: looking,
    }
}

fn keep_looking(cx: &App) -> Task<()> {
    cx.spawn(async move |cx| {
        loop {
            let look = cx.update(|cx| {
                let look = Rc::clone(&cx.global::<Programs>().look);
                look(cx)
            });
            let seen = look.await;
            cx.update(|cx| hand_out(seen, cx));
            cx.background_executor().timer(LOOK_EVERY).await;
        }
    })
}

fn hand_out(seen: Seen, cx: &mut App) {
    let watchers = &cx.global::<Programs>().watchers;
    let watchers: Vec<_> = watchers.iter().filter_map(Weak::upgrade).collect();
    for watcher in watchers {
        let answering = (watcher.answer)(seen.clone(), cx);
        watcher.answering.set(Some(answering));
    }
}

/// Looks with `look` from now on instead of at this computer (tests).
pub fn set_program_look(look: impl Fn(&App) -> Task<Seen> + 'static, cx: &mut App) {
    cx.default_global::<Programs>().look = Rc::new(look);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::TestAppContext;

    use super::*;

    /// Counts the looks.
    fn counted(cx: &mut TestAppContext) -> Rc<Cell<u32>> {
        let looks = Rc::new(Cell::new(0));
        let count = Rc::clone(&looks);
        cx.update(|cx| {
            let look = move |_: &App| {
                count.set(count.get() + 1);
                Task::ready(Some(Arc::from([])))
            };
            set_program_look(look, cx);
        });
        looks
    }

    /// A watch that notes `name` for each look, a second after it.
    fn watch(
        name: &'static str,
        told: &Rc<RefCell<Vec<&'static str>>>,
        cx: &mut TestAppContext,
    ) -> ProgramWatch {
        let told = Rc::clone(told);
        cx.update(|cx| {
            let answer = move |_: Seen, cx: &mut App| {
                let told = Rc::clone(&told);
                let timer = cx.background_executor().timer(Duration::from_secs(1));
                cx.spawn(async move |_| {
                    timer.await;
                    told.borrow_mut().push(name);
                })
            };
            watch_programs(answer, cx)
        })
    }

    fn wait(time: Duration, cx: &mut TestAppContext) {
        cx.executor().advance_clock(time);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn one_look_serves_all_who_want_it(cx: &mut TestAppContext) {
        let (looks, told) = (counted(cx), Rc::new(RefCell::new(Vec::new())));
        let sorted = || {
            let mut told = told.take();
            told.sort_unstable();
            told
        };
        let _streaming = watch("streaming", &told, cx);
        wait(Duration::from_secs(7), cx);
        assert_eq!((looks.get(), sorted()), (1, vec!["streaming"]));
        // The second one does not wait for the next round.
        let _game = watch("game", &told, cx);
        wait(Duration::from_secs(1), cx);
        assert_eq!((looks.get(), sorted()), (2, vec!["game", "streaming"]));
        for n in 3..7 {
            wait(LOOK_EVERY, cx);
            assert_eq!((looks.get(), sorted()), (n, vec!["game", "streaming"]));
        }
    }

    /// Edge cases: one of the two goes while its answer is on its way, and
    /// both are gone.
    #[gpui::test]
    fn the_looking_ends_with_the_last_who_wants_it(cx: &mut TestAppContext) {
        let (looks, told) = (counted(cx), Rc::default());
        let streaming = watch("streaming", &told, cx);
        let game = watch("game", &told, cx);
        cx.run_until_parked();
        let first = looks.get();
        drop(game);
        wait(Duration::from_secs(1), cx);
        assert_eq!(told.take(), ["streaming"], "a late answer is dropped");
        wait(LOOK_EVERY, cx);
        assert_eq!((looks.get(), told.take()), (first + 1, vec!["streaming"]));
        drop(streaming);
        wait(LOOK_EVERY * 4, cx);
        assert_eq!((looks.get(), told.take()), (first + 1, Vec::new()));
        let _again = watch("streaming", &told, cx);
        cx.run_until_parked();
        assert_eq!(looks.get(), first + 2, "it looks at once");
    }
}
