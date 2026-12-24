//! A second start for a capture that broke off, as Windows may end one when
//! the outputs change. Until then there is silence, as on Linux while the
//! sound server restarts.

use std::time::{Duration, Instant};

use super::{Event, SoundProblem, Stop};

/// Where a capture tells what it does.
pub(super) type Tell<'a> = dyn FnMut(Event<'_>) + 'a;

#[derive(Debug, Clone, Copy)]
pub(super) struct Timing {
    /// Before the new try: a new output needs a moment.
    pause: Duration,
    /// A capture that ran this long may break off and be tried again.
    long: Duration,
}

#[cfg(windows)]
pub(super) const TIMING: Timing = Timing {
    pause: Duration::from_secs(1),
    long: Duration::from_secs(10),
};

/// Runs `capture`, and once more when it fails after it ran. One that never
/// ran, or that fails again soon, is over. [`Event::Started`] is told once.
pub(super) fn run(
    timing: Timing,
    stop: &Stop,
    tell: &mut Tell<'_>,
    mut capture: impl FnMut(&mut Tell<'_>) -> Result<(), SoundProblem>,
) -> Result<(), SoundProblem> {
    let (mut started, mut again) = (false, false);
    loop {
        let mut since = None;
        let end = capture(&mut |event| {
            if event == Event::Started {
                since = Some(Instant::now());
                if std::mem::replace(&mut started, true) {
                    return;
                }
            }
            tell(event);
        });
        let ran = since.map(|since| since.elapsed());
        if end != Err(SoundProblem::Failed) || ran.is_none_or(|ran| again && ran < timing.long) {
            return end;
        }
        tracing::info!(target: "owncord_platform", ?ran, "app sound starts again");
        again = true;
        stop.wait(timing.pause);
        if stop.stopped() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::BLOCK;
    use super::*;

    const SOON: Timing = Timing {
        pause: Duration::ZERO,
        long: Duration::from_secs(600),
    };

    /// One capture: whether it starts and gives a block, and how it ends.
    type Try = (bool, Result<(), SoundProblem>);

    /// Runs captures as in `tries`: how it ended, how often it said that it
    /// started, the blocks that came and the tries it left.
    fn play(timing: Timing, tries: &[Try]) -> (Result<(), SoundProblem>, u32, u32, usize) {
        let (mut tries, mut starts, mut blocks) = (tries.iter(), 0, 0);
        let mut tell = |event: Event<'_>| match event {
            Event::Started => starts += 1,
            Event::Sound(_) => blocks += 1,
            Event::Ended(_) => panic!("the caller tells the end"),
        };
        let end = run(timing, &Stop::default(), &mut tell, |tell| {
            let (starts, end) = tries.next().unwrap();
            if *starts {
                tell(Event::Started);
                tell(Event::Sound(&[0; BLOCK]));
            }
            *end
        });
        (end, starts, blocks, tries.len())
    }

    const FAILED: Result<(), SoundProblem> = Err(SoundProblem::Failed);
    const GONE: Result<(), SoundProblem> = Err(SoundProblem::Gone);

    #[test]
    fn a_capture_that_breaks_off_goes_on_after_one_new_try() {
        let end = play(SOON, &[(true, FAILED), (true, Ok(()))]);
        assert_eq!(end, (Ok(()), 1, 2, 0));
        // One new try, whether it runs for a moment or does not start.
        let end = play(SOON, &[(true, FAILED), (true, FAILED), (true, Ok(()))]);
        assert_eq!(end, (FAILED, 1, 2, 1));
        let end = play(SOON, &[(true, FAILED), (false, FAILED), (true, Ok(()))]);
        assert_eq!(end, (FAILED, 1, 1, 1));
    }

    #[test]
    fn one_that_ran_for_long_gets_a_new_try_each_time() {
        let long = Timing {
            long: Duration::ZERO,
            ..SOON
        };
        let end = play(long, &[(true, FAILED), (true, FAILED), (true, GONE)]);
        assert_eq!(end, (GONE, 1, 3, 0));
        // Not when it does not start again.
        let end = play(long, &[(true, FAILED), (false, FAILED), (true, GONE)]);
        assert_eq!(end, (FAILED, 1, 1, 1));
    }

    #[test]
    fn an_end_with_another_reason_or_before_the_start_is_the_end() {
        for (first, starts) in [((true, GONE), 1), ((false, FAILED), 0), ((true, Ok(())), 1)] {
            let end = play(SOON, &[first, (true, Ok(()))]);
            assert_eq!(end, (first.1, starts, starts, 1));
        }
    }

    /// Edge case: the share stops while the new try waits.
    #[test]
    fn a_stop_ends_the_wait_for_the_new_try() {
        let stop = Arc::new(Stop::default());
        let theirs = Arc::clone(&stop);
        let timing = Timing {
            pause: Duration::from_secs(60),
            ..SOON
        };
        let (begun, mut tries) = (Instant::now(), 0);
        let end = run(timing, &stop, &mut |_| {}, |tell| {
            tries += 1;
            tell(Event::Started);
            let theirs = Arc::clone(&theirs);
            std::thread::spawn(move || theirs.stop());
            FAILED
        });
        assert_eq!((end, tries), (Ok(()), 1));
        assert!(begun.elapsed() < Duration::from_secs(30));
    }
}
