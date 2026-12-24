//! Returning to the connect screen, and where a server opens when the user is
//! back.

use std::sync::Arc;

use owncord_client::platform::deep_link::InviteInput;
use owncord_client::types::{SessionId, UserId};

use super::{Navigator, Route};

/// What the sign-in screen does as soon as it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnConnect {
    /// Signs in to a saved server.
    SignIn(ComeBack),
    /// Opens the Add Server dialog.
    AddServer,
    /// Takes an invite: the register dialog, filled in.
    Invite(InviteInput),
}

/// An [`OnConnect`] and the session that has to end first, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Wish {
    pub(super) after: Option<SessionId>,
    pub(super) to: OnConnect,
}

/// A server to sign in to again once its session is closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComeBack {
    /// The server's key.
    pub server: Arc<str>,
    /// The account that was signed in, when known.
    pub user: Option<UserId>,
}

impl Navigator {
    /// Back to the connect screen (sign-out, session ended); the settings
    /// window closes with the session.
    pub fn show_connect(&mut self) -> bool {
        if self.main == Route::Connect {
            return false;
        }
        self.settings = None;
        self.connect_in_use = false;
        self.main = Route::Connect;
        self.leave_channel();
        self.close_dm_surfaces();
        true
    }

    /// `session` ended: its DM tabs go.
    pub fn session_ended(&mut self, session: SessionId) -> bool {
        if let Some(wish) = &mut self.wish {
            wish.after = wish.after.filter(|s| *s != session);
        }
        self.last_main.remove(&session);
        self.recent.remove(&session);
        self.before.remove(&session);
        self.closing.retain(|c| c.0 != session);
        let had = self
            .dm_tabs
            .remove(&session)
            .is_some_and(|t| !t.ids().is_empty());
        if self.session() == Some(session) {
            return self.show_connect() || had;
        }
        had
    }
}
