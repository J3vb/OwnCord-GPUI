//! What the forms of the account say: why something was refused, and what a
//! button says while its request is out.

use owncord_client::account::AccountError;
use owncord_client::username_input::UsernameError;
use owncord_ui::Key;

use super::{AccountPage, Form};

impl AccountPage {
    /// What the open form says when it did not work.
    pub(super) fn failed(&self) -> Key {
        match &self.form {
            Some(Form::Name) => Key::AccountNameRefused,
            Some(Form::TotpStart) => Key::AccountTwoFactorOnFailed,
            Some(Form::TotpSetup(_)) => Key::AccountTwoFactorConfirmFailed,
            Some(Form::TotpOff) => Key::AccountTwoFactorOffFailed,
            Some(Form::NewCodes) => Key::AccountCodesFailed,
            Some(Form::KitStart) => Key::AccountKitFailed,
            Some(Form::Password) => Key::AccountPasswordRefused,
            Some(Form::Devices { .. }) => Key::AccountEndAllFailed,
            Some(Form::Delete) => Key::AccountDeleteFailed,
            _ => Key::AccountSecurityFailed,
        }
    }

    /// The label of the button that sends the open form, which is `label`
    /// until it is pressed.
    pub(super) fn send_label(&self, label: Key) -> Key {
        let word = match &self.form {
            Some(Form::Name) => Key::BusySaving,
            Some(Form::TotpSetup(_)) => Key::BusyVerifying,
            Some(Form::TotpOff) => Key::BusyDisabling,
            Some(Form::NewCodes) => Key::BusyRegenerating,
            Some(Form::KitStart) => Key::BusyCreating,
            Some(Form::Password) => Key::BusyChanging,
            Some(Form::Delete) => Key::BusyDeleting,
            _ => label,
        };
        label.or_busy(self.busy, word)
    }
}

/// The line for a refusal; `failed` when nothing more is known than that it
/// did not work.
pub(super) fn problem(e: AccountError, failed: Key) -> Key {
    match e {
        AccountError::WrongPassword => Key::AccountSecurityWrongPassword,
        AccountError::NewPassword => Key::AccountPasswordRefused,
        AccountError::WrongCode => Key::AccountTwoFactorCodeWrong,
        AccountError::SetupExpired => Key::AccountTwoFactorExpired,
        AccountError::TotpChanged => Key::AccountTwoFactorChanged,
        AccountError::TotpRequired => Key::AccountTwoFactorRequired,
        AccountError::LastAdmin => Key::AccountDeleteLastAdmin,
        AccountError::NameTaken => Key::AccountNameTaken,
        AccountError::NameRefused => Key::AccountNameRefused,
        AccountError::TimedOut => Key::ProfileTimedOut,
        AccountError::PasswordSignIn => Key::AccountPasswordSignIn,
        AccountError::RateLimited => Key::AccountSecurityTooMany,
        AccountError::Unconfirmed => Key::AccountUnconfirmed,
        _ => failed,
    }
}

/// The line for a name the client's own check refuses.
pub(super) fn name_problem(e: UsernameError) -> Key {
    match e {
        UsernameError::Reserved => Key::AccountNameReserved,
        UsernameError::Invisible => Key::AccountNameInvisible,
        UsernameError::Start => Key::AccountNameStart,
        UsernameError::Char => Key::AccountNameChars,
        UsernameError::MarkPlacement => Key::AccountNameMark,
        UsernameError::MarkStack => Key::AccountNameMarks,
        _ => Key::AccountNameLength,
    }
}
