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
    /// The user wants back on `to` once `session` ended: the connect screen
    /// signs in by itself then.
    pub fn come_back_to(&mut self, session: SessionId, to: ComeBack) {
        self.wish = Some(Wish {
            after: Some(session),
            to: OnConnect::SignIn(to),
        });
    }

    /// Shows the sign-in screen for `to`; the sessions stay signed in.
    pub fn go_to_connect(&mut self, to: OnConnect) {
        self.wish = Some(Wish { after: None, to });
        self.show_connect();
    }

    /// The user closed `session`'s server instead of coming back to it.
    pub fn stay_away(&mut self, session: SessionId) {
        self.wish.take_if(|w| w.after == Some(session));
    }

    /// Whether the user wants back on once `session` ended.
    pub(crate) fn comes_back_after(&self, session: SessionId) -> bool {
        self.wish.as_ref().is_some_and(|w| w.after == Some(session))
    }

    /// Whether the sign-in screen has something to do now.
    pub fn is_wanted_on_connect(&self) -> bool {
        self.wish.as_ref().is_some_and(|w| w.after.is_none())
    }

    /// The user does something on the sign-in screen.
    pub fn use_connect(&mut self) {
        self.connect_in_use = self.main == Route::Connect;
    }

    /// Whether the sign-in screen shows and nobody needs it: a server that
    /// is there may take its place.
    pub fn is_connect_idle(&self) -> bool {
        self.main == Route::Connect && !self.connect_in_use && !self.is_wanted_on_connect()
    }

    /// What the sign-in screen is to do, handed out once and only after the
    /// session it waits for ended.
    pub fn take_on_connect(&mut self) -> Option<OnConnect> {
        self.wish.take_if(|w| w.after.is_none()).map(|w| w.to)
    }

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
        self.dm_view.forget(session);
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
