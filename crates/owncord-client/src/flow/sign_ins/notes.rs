//! What a sign-in or a log out tells the user besides its result.

use crate::unsent::UnsentTrouble;

/// What the user should know after a sign-in or a log out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignInNote {
    /// A recovery code was used; so many are left.
    RecoveryCodesLeft(u32),
    /// The password was to be remembered and could not be saved.
    PasswordNotSaved,
    /// The session was to be kept for the next start and could not be saved.
    SessionNotKept,
    /// The system keychain did not open.
    NoKeychain,
    /// What the last run left unsent does not open; the file was moved aside.
    UnsentSetAside,
    /// What the last run left unsent could not be read now. The file stays,
    /// and nothing is kept in this run.
    UnsentNotRead,
    /// A log out left something in the keychain or on disk.
    LogOutNotRemoved,
    /// The server did not get the log out.
    LogOutNotTold,
    /// A removed server left something behind on this PC.
    ServerNotCleared,
}

impl From<UnsentTrouble> for SignInNote {
    fn from(trouble: UnsentTrouble) -> Self {
        match trouble {
            UnsentTrouble::SetAside => Self::UnsentSetAside,
            UnsentTrouble::NotRead => Self::UnsentNotRead,
        }
    }
}
