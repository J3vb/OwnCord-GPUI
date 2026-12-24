//! The viewer's own status. One choice is for every server, as in the current
//! client (`Client/src/lib/presence/userStatus.ts` in J3vb/OwnCord), and it
//! is kept for a server that is away or signed in to later (D-533).

use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use crate::settings::{SettingValue, registry};

fn now_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |t| i64::try_from(t.as_millis()).unwrap_or(i64::MAX))
}

/// Keeps `status`, chosen at `now_ms`, as the one of this computer.
fn remember(
    settings: &SettingsStore,
    status: UserStatus,
    until_ms: Option<i64>,
    now_ms: i64,
) -> PresenceChange {
    // Never the time of an earlier choice, whatever the clock does.
    let chosen = now_ms.max(settings.int(registry::STATUS_CHOSEN).saturating_add(1));
    let kept = settings.set_many(&[
        (
            registry::STATUS,
            SettingValue::Text(Arc::from(status.as_str())),
        ),
        (
            registry::STATUS_UNTIL,
            SettingValue::Int(until_ms.unwrap_or(0)),
        ),
        (registry::STATUS_CHOSEN, SettingValue::Int(chosen)),
    ]);
    if let Err(e) = kept {
        tracing::warn!(error = %e, "the chosen status is not kept");
    }
    PresenceChange {
        status: Some(status),
        until_ms,
        chosen_ms: Some(chosen),
        ..PresenceChange::default()
    }
}

/// The status of this computer at `now_ms`: Online once its time is up;
/// `None` before the first choice.
pub(super) fn chosen(settings: &SettingsStore, now_ms: i64) -> Option<PresenceChange> {
    let chosen = Some(settings.int(registry::STATUS_CHOSEN)).filter(|at| *at > 0)?;
    let until = Some(settings.int(registry::STATUS_UNTIL)).filter(|at| *at > 0);
    let over = until.is_some_and(|at| at <= now_ms);
    let status = if over {
        UserStatus::Online
    } else {
        UserStatus::from_wire(&settings.text(registry::STATUS))
    };
    Some(PresenceChange {
        status: Some(status),
        until_ms: until.filter(|_| !over),
        chosen_ms: Some(chosen),
        ..PresenceChange::default()
    })
}

/// Gives a session that starts the status of this computer. One its server
/// took before changes nothing there.
pub(super) fn hand_over(settings: &SettingsStore, session: &SessionHandle) {
    if let Some(chosen) = chosen(settings, now_ms()) {
        let _ = session.command(SessionCommand::SetPresence(chosen));
    }
}

impl ClientHandle {
    /// Makes `change` to the viewer's own status and custom status line. The
    /// status is for every server, also one that is away now or signed in to
    /// later; the line is for `session` alone. Changes wait for each
    /// server's one-per-10-s budget; the viewer's member row shows the new
    /// status at once, the line once the server's `presence` comes back
    /// (UI-14). [`UserStatus::Offline`] is not a choice and is ignored.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`], for `session`.
    pub fn set_presence(
        &self,
        session: SessionId,
        mut change: PresenceChange,
    ) -> Result<(), ClientError> {
        change.status = change.status.filter(|s| *s != UserStatus::Offline);
        if change.status.is_none() && change.custom_status.is_none() {
            return Ok(());
        }
        if let Some(status) = change.status {
            // Kept before the sessions are listed: one that starts meanwhile
            // finds it.
            let chosen = remember(&self.inner.settings, status, change.until_ms, now_ms());
            change.chosen_ms = chosen.chosen_ms;
            let others: Vec<SessionHandle> = lock(&self.inner.registry)
                .sessions
                .iter()
                .filter(|(id, _)| **id != session)
                .map(|(_, e)| e.session.handle())
                .collect();
            for other in others {
                if let Err(e) = other.command(SessionCommand::SetPresence(chosen.clone())) {
                    tracing::warn!(error = %e, "a server does not get the new status");
                }
            }
        }
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::SetPresence(change))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_kept_ends_with_its_time_and_every_choice_is_a_new_one() {
        let settings = SettingsStore::new();
        assert_eq!(chosen(&settings, 5), None, "nothing chosen yet");
        let first = remember(&settings, UserStatus::Dnd, Some(100), 10);
        assert_eq!(chosen(&settings, 99), Some(first.clone()));
        let after = chosen(&settings, 100).unwrap();
        assert_eq!(
            (after.status, after.until_ms, after.chosen_ms),
            (Some(UserStatus::Online), None, first.chosen_ms)
        );
        // The clock went back.
        let second = remember(&settings, UserStatus::Dnd, None, 3);
        assert_eq!(second.chosen_ms, Some(11));
        assert_eq!(chosen(&settings, 500), Some(second));
    }
}
