//! Systems that give no app the sound of another one.

use super::{App, Sink, SoundProblem, Stop, Target};

pub(super) fn available() -> bool {
    false
}

pub(super) fn apps() -> Result<Vec<App>, SoundProblem> {
    Err(SoundProblem::Unsupported)
}

pub(super) fn run(_target: &Target, _stop: &Stop, _sink: &mut Sink) -> Result<(), SoundProblem> {
    Err(SoundProblem::Unsupported)
}
