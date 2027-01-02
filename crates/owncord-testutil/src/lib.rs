//! `owncord-testutil` (dev).
//!
//! Owns: test helpers shared by the workspace: ways to wait for something without
//! a fixed sleep, recorded sounds, and what a machine may lack.
//!
//! Never: a normal dependency of a production crate. It is used through
//! `[dev-dependencies]` only (`cargo xtask check-deps` enforces this).
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4.

mod recording;
mod wait;

pub use recording::recording;
pub use wait::{nap, until, until_and_stays, until_blocking};

/// What a test cannot do without on this machine, such as a screen or an
/// encoder. A PC may lack it, and the test leaves that part out. The CI
/// machines have it: there its absence is a failure, since nobody reads what
/// a passing test left out.
#[must_use]
pub fn needs<T>(what: &str, found: Option<T>) -> Option<T> {
    needs_on(std::env::var_os("CI").is_some(), what, found)
}

fn needs_on<T>(ci: bool, what: &str, found: Option<T>) -> Option<T> {
    assert!(found.is_some() || !ci, "this machine has no {what}");
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_part_is_left_out_on_a_pc() {
        assert_eq!(needs_on(false, "screen", None::<u8>), None);
        assert_eq!(needs_on(true, "screen", Some(1)), Some(1));
    }

    #[test]
    #[should_panic = "this machine has no screen"]
    fn a_missing_part_fails_in_ci() {
        let _ = needs_on(true, "screen", None::<u8>);
    }
}
