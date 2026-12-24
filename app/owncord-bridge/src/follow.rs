//! Following a value of the client that changes.

use gpui::{App, Task};
use tokio::sync::watch;

/// Calls `each` with the newest value after every change of `rx`, until the
/// sender goes or the task is dropped. Its owner keeps the task
/// (`docs/decisions/D-36.md`).
///
/// The value `rx` holds now is not a change: the caller takes it first, or
/// calls `rx.mark_changed()` to have `each` start with it. Changes in quick
/// succession may come as one, with the last value; the last value before the
/// sender goes always comes.
///
/// `each` gets a copy, so it may change what it follows. It needs no runtime
/// and goes on when that ends.
pub fn follow<T: Clone + 'static>(
    mut rx: watch::Receiver<T>,
    cx: &App,
    mut each: impl FnMut(T, &mut App) + 'static,
) -> Task<()> {
    cx.spawn(async move |cx| {
        while rx.changed().await.is_ok() {
            let now = rx.borrow_and_update().clone();
            cx.update(|cx| each(now, cx));
        }
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::TestAppContext;

    use super::*;

    type Seen = Rc<RefCell<Vec<u32>>>;

    fn noting(rx: watch::Receiver<u32>, cx: &mut TestAppContext) -> (Task<()>, Seen) {
        let seen = Seen::default();
        let note = Rc::clone(&seen);
        let task = cx.update(|cx| follow(rx, cx, move |now, _| note.borrow_mut().push(now)));
        (task, seen)
    }

    #[gpui::test]
    fn changes_in_quick_succession_give_the_last_value(cx: &mut TestAppContext) {
        let (tx, rx) = watch::channel(0);
        let (_task, seen) = noting(rx, cx);
        cx.run_until_parked();
        assert!(seen.borrow().is_empty(), "the value at the start");
        tx.send(1).unwrap();
        cx.run_until_parked();
        tx.send(2).unwrap();
        tx.send(3).unwrap();
        cx.run_until_parked();
        assert_eq!(*seen.borrow(), [1, 3]);
    }

    #[gpui::test]
    fn the_last_value_comes_before_the_end(cx: &mut TestAppContext) {
        let (tx, rx) = watch::channel(0);
        let (task, seen) = noting(rx, cx);
        // Before the task ran at all.
        tx.send(1).unwrap();
        cx.run_until_parked();
        assert!(!task.is_ready());
        tx.send(2).unwrap();
        drop(tx);
        cx.run_until_parked();
        assert_eq!(*seen.borrow(), [1, 2]);
        assert!(task.is_ready(), "it ends with the sender");
    }

    #[gpui::test]
    fn a_value_marked_as_changed_comes_first(cx: &mut TestAppContext) {
        let (tx, mut rx) = watch::channel(5);
        rx.mark_changed();
        let (_task, seen) = noting(rx, cx);
        cx.run_until_parked();
        assert_eq!(*seen.borrow(), [5]);
        tx.send(6).unwrap();
        cx.run_until_parked();
        assert_eq!(*seen.borrow(), [5, 6]);
    }

    /// The channel is not held while `each` runs, and what `each` sends is a
    /// change like any other.
    #[gpui::test]
    fn each_may_change_what_it_follows(cx: &mut TestAppContext) {
        let (tx, rx) = watch::channel(0);
        let (back, seen) = (tx.clone(), Seen::default());
        let note = Rc::clone(&seen);
        let _task = cx.update(|cx| {
            follow(rx, cx, move |now, _| {
                note.borrow_mut().push(now);
                if now < 3 {
                    back.send(now + 1).unwrap();
                }
            })
        });
        tx.send(1).unwrap();
        cx.run_until_parked();
        assert_eq!(*seen.borrow(), [1, 2, 3]);
    }
}
