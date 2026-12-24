//! A kept sign-in that its server refuses only after the launch started a
//! session with it (D-563): the saved password signs in instead, as it does
//! when the server answers the launch in time (D-242).

use std::future::Future;

use owncord_proto::SessionId;

use super::{Live, SignInNote, SignIns, StepFailure, StepResult};
use crate::client::TeardownKind;
use crate::signin::SignedIn;
use crate::types::FailureKind;

impl SignIns {
    /// Signs in anew to the server of `session`, which the launch started and
    /// the server refused, and puts the new session in its place. Nothing is
    /// asked of the user: a step that needs them fails, and `session` is left
    /// as it is. `None` when the user closed it or took over, or when nothing
    /// is remembered for its account.
    pub fn renew(
        &self,
        session: SessionId,
    ) -> impl Future<Output = Option<StepResult>> + Send + 'static {
        let account = self.client.sign_in_of(session);
        let account = account.filter(|account| self.remembers_password(account));
        let anew = account.map(|account| self.at_launch(account.key, Some(session)));
        async move { anew?.await }
    }

    /// Ends the session this attempt takes the place of, as an account has one
    /// at a time, and hands `signed` back. Its sign-in stays noted, so the
    /// user can still log out, close it or remove its server
    /// ([`Self::note_started`]). It fails when they did already, or took over;
    /// `signed` is ended with the attempt then.
    pub(super) async fn make_room(&self, signed: SignedIn) -> Result<SignedIn, StepFailure> {
        let Some(old) = self.with(|s| s.replaces) else {
            return Ok(signed);
        };
        if !self.attempt.is_cancelled() && self.client.make_place(old).await {
            return Ok(signed);
        }
        self.attempt.give_up();
        // A kept one stays good for the next time.
        if !signed.kept {
            self.with(|s| s.signed = Some(signed));
        }
        Err(FailureKind::Session.into())
    }

    /// Whether the user left the sign-in of `old`, if any, as it is.
    pub(super) fn is_left_alone(&self, old: Option<SessionId>) -> bool {
        old.is_none_or(|old| self.client.sign_in_of(old).is_some())
    }

    /// Whether the user left the sign-in this attempt replaces, if any, as it
    /// is; else the attempt is given up.
    pub(super) fn is_wanted(&self) -> bool {
        let wanted = self.is_left_alone(self.with(|s| s.replaces));
        if !wanted {
            self.attempt.give_up();
        }
        wanted
    }

    /// Notes that `session` signed in as `live`, in the place of the session
    /// `replaces`. When the user ended that one while this one started, this
    /// one ends too. What it saved stays, as after a closed tab: a log out and
    /// a removed server clear it once the attempt is over
    /// ([`Self::end_replaced`], [`Self::forget_server`]).
    pub(super) async fn note_started(
        &self,
        session: SessionId,
        live: Live,
        replaces: Option<SessionId>,
    ) -> Result<(), StepFailure> {
        let Some(old) = replaces else {
            self.client.note_sign_in(session, live);
            return Ok(());
        };
        if self.client.take_place(old, session, live) {
            return Ok(());
        }
        self.client
            .teardown(session, TeardownKind::SwitchServer)
            .await;
        self.attempt.give_up();
        Err(FailureKind::Session.into())
    }

    /// The log out of `account`, whose `session` ended before it: the launch
    /// was replacing it. The new session ends as well, and what the two saved
    /// goes. Returns what the user should know.
    pub(super) async fn end_replaced(&self, session: SessionId, account: &Live) -> Vec<SignInNote> {
        let Some(user) = account.user else {
            return Vec::new();
        };
        self.take_over(&account.key).await;
        let over = self.client.ended(session).await;
        // The new session counted as a sign-in after the log out.
        self.profiles.log_out(&account.key, user);
        let gone = self.remove_left(vec![(account.key.clone(), user)]).await;
        if !over {
            // It may still write: the next start looks again.
            self.profiles.log_out(&account.key, user);
        }
        if gone {
            return Vec::new();
        }
        tracing::warn!("log out finished with leftovers");
        vec![SignInNote::LogOutNotRemoved]
    }
}
