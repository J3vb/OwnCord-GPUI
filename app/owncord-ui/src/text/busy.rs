//! What a button says while its work goes on, word for word as in J3vb/OwnCord
//! (AGPL-3.0) `Client/src/i18n/`.

use super::Key;

keys! {
    /// Ban.
    BusyBanning = "Banning...";
    /// Change Password.
    BusyChanging = "Changing...";
    /// Create.
    BusyCreating = "Creating...";
    /// Delete.
    BusyDeleting = "Deleting...";
    /// Disable 2FA.
    BusyDisabling = "Disabling...";
    /// Regenerate codes.
    BusyRegenerating = "Regenerating...";
    /// Retry, for a ban.
    BusyRetrying = "Retrying...";
    /// Save.
    BusySaving = "Saving...";
    /// Send warning.
    BusySending = "Sending...";
    /// Send report.
    BusyReport = "Sending report…";
    /// Unblock.
    BusyUnblocking = "Unblocking…";
    /// Verify.
    BusyVerifying = "Verifying...";
    /// Withdraw.
    BusyWithdrawing = "Withdrawing…";
}

impl Key {
    /// This label, or `word` while its work goes on.
    #[must_use]
    pub const fn or_busy(self, busy: bool, word: Self) -> Self {
        if busy { word } else { self }
    }
}
