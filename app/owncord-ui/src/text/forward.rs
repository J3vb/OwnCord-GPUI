//! Forwarding a message: the window that picks where to, and what a
//! forwarded message shows. The wording follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/i18n/forward.ts`.

keys! {
    /// In the message menu.
    MenuForward = "Forward";
    /// The window's title.
    ForwardTitle = "Forward message";
    /// In the empty search field.
    ForwardSearch = "Search channels and DMs";
    /// The search finds nothing.
    ForwardEmpty = "No matching channels or DMs";
    /// Under the list.
    ForwardPicked = "{n} of {max} selected";
    /// Under the list with as many as go.
    ForwardFull = "You can pick up to {max}";
    /// In the empty field for a text of the user's own.
    ForwardNote = "Add a message (optional)";
    /// The text is over the limit.
    ForwardNoteLong = "Your message is too long.";
    /// Sends it.
    ForwardSend = "Forward";
    /// Sends the failed ones again.
    ForwardRetry = "Retry failed";
    /// Closes the window after a failure.
    ForwardDone = "Done";
    /// A target whose turn is still to come.
    ForwardWaiting = "Waiting";
    /// A target being sent to.
    ForwardSending = "Sending\u{2026}";
    /// A target that has it.
    ForwardSent = "Sent";
    /// A target that failed.
    ForwardFailed = "Failed: {reason}";
    /// A target that has the message but not the user's own text.
    ForwardNoteFailed = "Forwarded, but your message wasn't sent: {reason}";
    /// After all of them have it.
    ForwardToastOne = "Message forwarded";
    /// After all of them have it.
    ForwardToast = "Message forwarded to {n} places";
    /// Why: no permission.
    ForwardForbidden = "You can't post there.";
    /// Why: the message is gone.
    ForwardGone = "The message is no longer available.";
    /// Why: too many at once.
    ForwardRateLimited = "Too many forwards. Wait a moment.";
    /// Why: slow mode.
    ForwardSlowMode = "Slow mode is on there.";
    /// Why: the user is timed out.
    ForwardTimedOut = "You're timed out.";
    /// Why: its files are gone.
    ForwardFilesGone = "Its files are no longer available.";
    /// Why: no connection.
    ForwardOffline = "Not connected";
    /// Why: no answer came; the same message is never posted twice.
    ForwardUnconfirmed = "Delivery not confirmed, retrying is safe";
    /// Why: anything else.
    ForwardOther = "Couldn't forward it.";
    /// Over a forwarded message.
    Forwarded = "Forwarded";
    /// Beside where it comes from: shows the original.
    ForwardJump = "Jump";
}
