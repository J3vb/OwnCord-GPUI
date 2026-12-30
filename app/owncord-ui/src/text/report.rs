//! An open report: its evidence, actions, notes and history.
//!
//! Ported from J3vb/OwnCord `Client/src/i18n/moderation.ts` and `reports.ts`
//! (AGPL-3.0).

keys! {
    /// The heading over the evidence.
    ModEvidence = "Evidence";
    /// Under the evidence.
    ModEvidenceHint = "Copied when the report was sent. Links, pictures and files are not loaded.";
    /// No messages.
    ModEvidenceNone = "No messages were saved with this report.";
    /// The server sent messages this build cannot read.
    ModEvidenceUnread = "Some of the saved messages can't be read by this version of OwnCord.";
    /// Beside the reported message's author.
    ModEvidenceReported = "Reported message";
    /// A message without text.
    ModEvidenceNoText = "No text";
    /// A file: name, type and size.
    ModEvidenceFile = "{name} ({type}, {size})";
    /// The evidence is from a channel for adults.
    ModEvidenceConsent = "This evidence comes from an age-restricted channel. It is shown only after you confirm that you want to see content from that channel.";
    /// Shows it.
    ModEvidenceAgree = "Show content from this channel";
    /// It cannot be shown.
    ModEvidenceUnavailable = "This evidence can't be shown: the channel it came from can no longer be checked.";

    /// The heading over the actions.
    ModActions = "Actions";
    /// The window of an action that did not go out.
    ModNotSent = "Nothing was sent: the report changed while this window was open. Close it and look again.";
    /// Instead of the actions, for a member of the same or a higher role.
    ModAsHigh = "Their role isn't below yours, so somebody with a higher role has to act on them.";
    /// Under the actions.
    ModActionsHint = "Only on members whose role is below yours.";
    /// Warns the member.
    ModWarn = "Warn";
    /// Times them out.
    ModTimeOut = "Time out";
    /// Deletes the message.
    ModRemove = "Remove message";
    /// Bans them.
    ModBan = "Ban";
    /// The message is gone.
    ModRemoved = "The reported message was already removed.";
    /// A timeout from this report runs.
    ModTimeoutRuns = "The timeout from this report runs until {time}.";
    /// Nobody took the report.
    ModTakeHint = "No one is reviewing this report yet. Take it to act on it, add notes and close it.";
    /// Takes it.
    ModTake = "Take this report";
    /// Somebody else took it.
    ModTakenHint = "Another moderator is reviewing this report. Only they can act on it.";
    /// The user sent it.
    ModOwnReport = "You sent this report, so another moderator has to review it.";

    /// The heading over the notes.
    ModNotes = "Internal notes";
    /// No notes.
    ModNotesNone = "No notes yet.";
    /// The notes are kept from the reporter.
    ModNotesHidden = "Internal notes are hidden from you because you sent this report.";
    /// The notes of a closed report are gone.
    ModNotesGone = "The notes are no longer kept: this server removes them some time after a report closes.";
    /// The empty note field.
    ModNotePlaceholder = "Only moderators can read notes";
    /// Adds it.
    ModNoteAdd = "Add note";
    /// It is empty.
    ModNoteEmpty = "Write a note first.";
    /// A text over its limit.
    ModTooLong = "This can have at most {max} characters.";
    /// Who wrote it and when.
    ModNoteBy = "{name} · {time}";

    /// The heading over the outcomes.
    ModClose = "Close the report";
    /// Closes it.
    ModCloseButton = "Close report";
    /// Under it.
    ModCloseHint = "A closed report can't be reopened.";
    /// Nothing is picked.
    ModClosePick = "Choose an outcome first.";

    /// The heading over the history.
    ModHistory = "History";
    /// A line of it with its time.
    ModHistoryLine = "{what} · {time}";
    /// The report was sent.
    ModHistorySent = "Report sent for {reason}";
    /// It was taken.
    ModHistoryTaken = "{name} took the report";
    /// A note was added.
    ModHistoryNoted = "{name} added a note";
    /// It was closed.
    ModHistoryClosed = "{name} closed the report: {outcome}";
    /// Something newer.
    ModHistoryOther = "{name} changed the report";
    /// An action was taken.
    ModHistoryAction = "{name}: {action}";
    /// Its reason.
    ModHistoryReason = "Reason: {reason}";
    /// Until when.
    ModHistoryUntil = "Until {time}";
    /// When it was taken back.
    ModHistoryLifted = "Ended early {time}";
    /// An action: a warning.
    ModKindWarning = "Warning";
    /// A timeout.
    ModKindTimeout = "Timeout";
    /// A removed message.
    ModKindRemoval = "Message removed";
    /// Signed out.
    ModKindKick = "Signed out everywhere";
    /// A ban.
    ModKindBan = "Ban";
    /// A newer action.
    ModKindOther = "Moderator action";
}
