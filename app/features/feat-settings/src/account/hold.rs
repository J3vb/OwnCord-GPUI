//! What on the account page has to be answered or written down before the
//! page goes.

use gpui::Context;

use super::{AccountPage, Form, Row};

/// What stands in the way of leaving the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// Nothing.
    Free,
    /// A request is out whose secret is lost by leaving: stay until it
    /// is answered.
    Waiting,
    /// A secret is on screen that cannot be shown again: ask first.
    Secret,
    /// The code of a two-factor setup is on screen, and may be in the
    /// user's app already: ask first.
    Setup,
}

impl AccountPage {
    /// Whether the page can be left.
    #[must_use]
    pub fn hold(&self) -> Hold {
        match &self.form {
            _ if self.awaits_secret => Hold::Waiting,
            // The recovery codes are on screen while the server turns
            // two-factor on.
            Some(Form::TotpSetup(_)) if self.busy => Hold::Waiting,
            Some(Form::TotpSetup(setup)) if setup.unconfirmed => Hold::Secret,
            Some(Form::TotpSetup(_)) => Hold::Setup,
            Some(Form::Codes(_) | Form::KitSecret(_)) => Hold::Secret,
            _ => Hold::Free,
        }
    }

    /// The user leaves a secret behind.
    pub fn drop_secret(&mut self, cx: &mut Context<Self>) {
        if matches!(self.hold(), Hold::Secret | Hold::Setup) {
            self.form = None;
            cx.notify();
        }
    }

    /// A request is out or a secret shows: only that form takes input.
    pub(crate) fn locked(&self) -> bool {
        self.busy || self.hold() != Hold::Free
    }

    /// Whether `row`'s button waits for the open form. A started two-factor
    /// setup can still be cancelled by its own.
    pub(crate) fn row_waits(&self, row: Row) -> bool {
        self.locked() && !(self.hold() == Hold::Setup && self.open_row() == Some(row))
    }
}
