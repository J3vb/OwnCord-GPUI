//! An install that never had a good answer from its channel says so in the
//! end.

use jiff::{SignedDuration, Timestamp};
use owncord_persist::DocFile;
use owncord_persist::update_state::UpdateStateFile;

use super::{UpdateError, Updater, blocking, state_error};

/// How long it waits for one before it says so.
const FIRST_ANSWER: SignedDuration = SignedDuration::from_hours(30 * 24);

impl Updater {
    /// Until when this install, which never had a good answer, waits for its
    /// first one. The first check that fails starts the wait.
    pub(super) async fn first_answer_by(
        &self,
        mut state: DocFile<UpdateStateFile>,
        now: Timestamp,
    ) -> Result<i64, UpdateError> {
        // A clock that was ahead would make the wait longer.
        let since = match state.value.asking_since {
            Some(since) if since <= now.as_second() => since,
            _ => {
                state.value.asking_since = Some(now.as_second());
                blocking(move || state.save().map_err(state_error)).await?;
                now.as_second()
            }
        };
        Ok(since.saturating_add(FIRST_ANSWER.as_secs()))
    }
}
