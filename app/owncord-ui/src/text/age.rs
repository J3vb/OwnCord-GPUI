//! Age-restricted channels: the question before one, and its follow-ups.
//! The texts are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/i18n/nsfwConsent.ts` and `Client/src/i18n/shell.ts`.

keys! {
    /// The question in place of the messages (UI-112): `{channel}`.
    AgeTitle = "#{channel} is age-restricted";
    /// Why it asks.
    AgeBody =
        "A moderator marked this channel as age-restricted. Its messages, images and files are not loaded until you agree to view them.";
    /// How far the choice reaches.
    AgeScope =
        "Your choice is saved to your account on this server, so it applies on every device you sign in with. You can withdraw it at any time from this channel.";
    /// The button that agrees.
    AgeView = "View channel";
    /// The same button while the server is being asked.
    AgeSaving = "Saving your choice\u{2026}";
    /// The button that declines.
    AgeBack = "Go back";
    /// The server did not take the choice.
    AgeFailed =
        "Couldn't save your choice, so the channel stays hidden. Check your connection and try again.";
    /// The line above the messages of a channel the viewer agreed to.
    AgeAgreed = "Age-restricted channel. You agreed to view its content.";
    /// Its button.
    AgeWithdraw = "Withdraw consent";
    /// The server did not take the withdrawal.
    AgeWithdrawFailed = "Couldn't withdraw your consent, so the channel stays open. Try again.";
    /// The mark on such a channel's row in the sidebar.
    AgeMark = "Age-restricted channel";
}
