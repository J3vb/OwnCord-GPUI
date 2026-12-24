//! What the sign-in screen is asked to do.

use owncord_client::types::SessionId;

use super::{ComeBack, Navigator, OnConnect, Route, Wish};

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
}
