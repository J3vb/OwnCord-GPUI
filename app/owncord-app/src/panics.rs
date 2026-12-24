//! The panic hook (DIAG-2, architecture 6.4): a panic leaves its thread, its
//! place, its reason and the calls it came through in the log, also where
//! nobody sees the error output.

use std::io::{IsTerminal as _, stderr};
use std::panic::{set_hook, take_hook};
use std::sync::OnceLock;
use std::thread;

use owncord_client::last_run::RunWatch;
use owncord_client::platform::stack;

use crate::logging::FLUSH;

/// The run in progress, once there is one.
static RUN: OnceLock<RunWatch> = OnceLock::new();

/// A panic that ends the app goes into the file of `run` too.
pub fn watch(run: RunWatch) {
    // Set once, by `main`.
    let _ = RUN.set(run);
}

/// Installs the hook. First in `main`: a panic before the log is set up goes
/// to the error output, as without the hook.
pub fn install() {
    let before = take_hook();
    set_hook(Box::new(move |info| {
        let me = thread::current();
        let name = me.name().unwrap_or("unnamed");
        let at = info.location().map(ToString::to_string).unwrap_or_default();
        let why = reason(info.payload_as_str().unwrap_or("no reason given"));
        let stack = stack::calls();
        tracing::error!(thread = name, at, stack, "panic: {why}");
        if stderr().is_terminal() || !tracing::dispatcher::has_been_set() {
            before(info);
        }
        // The app may end here.
        if name == "main" {
            if let Some(run) = RUN.get() {
                run.panicked(&format!("{why} at {at}"), &stack);
            }
            #[expect(
                clippy::disallowed_methods,
                reason = "nothing runs on after this; the log has its own writer thread"
            )]
            thread::sleep(FLUSH);
        }
    }));
}

/// The panic's message without the value some end with (`unwrap` on an
/// error, a failed comparison): it could hold what a message or a name says
/// (LOG-1).
fn reason(message: &str) -> &str {
    let first = message.lines().next().unwrap_or_default();
    first.split(" value: ").next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_names_no_value() {
        let unwrap = "called `Result::unwrap()` on an `Err` value: \"hello secret\"";
        assert_eq!(reason(unwrap), "called `Result::unwrap()` on an `Err`");
        let compare = "assertion `left == right` failed\n  left: \"secret\"\n right: 1";
        assert_eq!(reason(compare), "assertion `left == right` failed");
        let index = "index out of bounds: the len is 3 but the index is 5";
        assert_eq!(reason(index), index);
        assert_eq!(reason(""), "");
    }
}
