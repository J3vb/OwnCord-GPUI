//! Ending one signed-in device or one API token of the account page.

use gpui::{Context, Window};
use owncord_client::account::AccountError;
use owncord_ui::{Key, Text, Toast, ToastKind};

use super::{AccountPage, Form, Row, put_back, take_row};

impl AccountPage {
    /// Signs one device out; its row goes at once and comes back when the
    /// server refuses.
    pub fn sign_out_device(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gone) = take_row(&mut self.devices, |d| d.id == id) else {
            return;
        };
        self.call(
            move |api| async move { api.sign_out_device(id).await },
            |this, answer, current, _, cx| match answer {
                _ if !current => {}
                Ok(()) => this.finish(Row::Devices, Key::AccountSignedInEnded, cx),
                Err(AccountError::NotFound) => {}
                Err(_) => {
                    put_back(&mut this.devices, gone, |a, b| a.id == b.id);
                    this.not_ended(Key::AccountSignedInEndFailed, cx);
                }
            },
            window,
            cx,
        );
        self.problem = None;
        cx.notify();
    }

    /// Revokes one API token, as [`Self::sign_out_device`].
    pub fn revoke_token(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gone) = take_row(&mut self.tokens, |t| t.id == id) else {
            return;
        };
        self.call(
            move |api| async move { api.revoke_api_token(id).await },
            |this, answer, current, _, cx| match answer {
                _ if !current => {}
                Ok(()) => this.finish(Row::Devices, Key::AccountTokensRevoked, cx),
                Err(AccountError::NotFound) => {}
                Err(_) => {
                    put_back(&mut this.tokens, gone, |a, b| a.id == b.id);
                    this.not_ended(Key::AccountTokensRevokeFailed, cx);
                }
            },
            window,
            cx,
        );
        self.problem = None;
        cx.notify();
    }

    /// The server kept a row of the devices: said there, or in a notice when
    /// something else is open by now.
    fn not_ended(&mut self, line: Key, cx: &mut Context<Self>) {
        if matches!(self.form, Some(Form::Devices { .. })) {
            self.problem = Some(line);
        } else {
            Toast::new(ToastKind::Error, Text::new(line)).show(cx);
        }
    }
}
