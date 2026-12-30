//! An open report: its evidence, actions, notes and history.
//!
//! Ported from J3vb/OwnCord `Client/src/i18n/moderation.ts` and `reports.ts`
//! (AGPL-3.0).

keys! {
    /// The heading over the evidence.
    ModEvidence = "Evidence";
    /// Under the evidence.
    ModEvidenceHint = "Captured {date}, when the report was sent. Shown as plain text: links and media are not loaded.";
    /// No messages.
    ModEvidenceNone = "No messages were captured with this report.";
    /// The server sent messages this build cannot read.
    ModEvidenceUnread = "Some of the saved messages can't be read by this version of OwnCord.";
    /// Beside the reported message's author.
    ModEvidenceReported = "Reported message";
    /// A message without text.
    ModEvidenceNoText = "No text";
    /// A file: name, type and size.
    ModEvidenceFile = "{name} ({type}, {size})";
    /// The evidence is from a channel for adults.
    ModEvidenceConsent = "This evidence comes from an age-restricted channel. It is shown only after you confirm, for your account, that you want to see that channel's content.";
    /// Shows it.
    ModEvidenceAgree = "Show content from this channel";
    /// It cannot be shown.
    ModEvidenceUnavailable = "This evidence can't be shown: the channel it came from can no longer be checked.";
    /// Under evidence with files.
    ModEvidenceByReference = "Attachments are kept by reference only. The files are not part of the report and may have been deleted.";
    /// Over the history of a report.
    ModHistoryHint = "Recorded by the server. History can't be edited or deleted.";
    /// A report without a history.
    ModHistoryNone = "No history recorded.";
    /// The user took this report.
    ModReportMine = "You're reviewing this report.";
    /// The user took this appeal.
    ModAppealMine = "You're reviewing this appeal.";
    /// Heading over the button that opens the report of an appeal.
    ModAppealReport = "Linked report";
    /// Under that heading.
    ModAppealReportHint = "This action was taken with a report. Its evidence and internal notes stay in Reports.";
    /// Over the note that goes with a decision.
    ModDecisionNoteHint = "The appellant sees this note with the decision. It isn't an internal note: keep report details and other members out of it. Optional, up to 2,000 characters. Line breaks are sent as spaces.";
    /// Under a decision that was made.
    ModDecisionSeen = "The appellant sees the decision and this note in their Safety settings, never who decided it.";
    /// What an overturn did.
    ModOverturnedBan = "Overturning lifted the ban, unless a later ban replaced it.";
    /// What an overturn did.
    ModOverturnedRemoval = "Overturning a removal is recorded only: the removed message wasn't restored.";
    /// What an overturn did.
    ModOverturnedTimeout = "Overturning lifted the timeout if it was still running; the appealed action above shows when it ended.";
    /// What an overturn did.
    ModOverturnedWarning = "Overturning cleared the warning from the member's notices.";

    /// The heading over the actions.
    ModActions = "Actions";
    /// The window of an action that did not go out.
    ModNotSent = "Nothing was sent: the report changed while this window was open. Close it and look again.";
    /// Instead of the actions, for a member of the same or a higher role.
    ModAsHigh = "Their role isn't below yours, so somebody with a higher role has to act on them.";
    /// Under the actions.
    ModActionsHint = "Linked to this report. The member sees a warning or timeout with the reason you give. The server accepts actions only on members whose role is below yours.";
    /// Warns the member.
    ModWarn = "Warn";
    /// Times them out.
    ModTimeOut = "Time out";
    /// Bans them.
    ModBan = "Ban";
    /// The message is gone.
    ModRemoved = "The reported message was already removed.";
    /// A timeout from this report runs.
    ModTimeoutRuns = "This report's timeout runs until {time}.";
    /// Nobody took the report.
    ModTakeHint = "No one is reviewing this report yet. Take it to add notes and close it.";
    /// Takes it.
    ModTake = "Take this report";
    /// Somebody else took it.
    ModTakenHint = "Another moderator is reviewing this report. Only they can add notes to it or close it here.";
    /// The user sent it.
    ModOwnReport = "You sent this report, so another moderator has to review it.";

    /// The heading over the notes.
    ModNotes = "Internal notes";
    /// No notes.
    ModNotesNone = "No notes yet.";
    /// The notes are kept from the reporter.
    ModNotesHidden = "Internal notes are hidden from you because you sent this report.";
    /// The notes of a closed report are gone.
    ModNotesGone = "Note text is no longer kept: this server removes it some time after a report closes, or when the reported account is deleted.";
    /// The empty note field.
    ModNotePlaceholder = "Only moderators can read notes: the reporter and the reported account never see them. Line breaks are saved as spaces.";
    /// Adds it.
    ModNoteAdd = "Add note";
    /// It is empty.
    ModNoteEmpty = "Write a note first.";
    /// A text over its limit.
    ModTooLong = "A reason can have at most {max} characters.";
    /// A note is too long.
    ModNoteTooLong = "A note can have at most {max} characters.";
    /// Who wrote it and when.
    ModNoteBy = "{name} · {time}";

    /// The heading over the outcomes.
    ModClose = "Close report";
    /// Closes it.
    ModCloseButton = "Close report";
    /// Under it.
    ModCloseHint = "A closed report can't be reopened or changed. Its history stays as it is.";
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
    ModHistoryNoted = "{name} added an internal note";
    /// It was closed.
    ModHistoryClosed = "{name} closed the report: {outcome}";
    /// Something newer.
    ModHistoryOther = "{name} updated the report";
    /// An action was taken.
    ModHistoryAction = "{name}: {action}";
    /// Its reason.
    ModHistoryReason = "Reason: {reason}";
    /// Until when.
    ModHistoryUntil = "Until {time}";
    /// When it was taken back.
    ModHistoryLifted = "Lifted {time}";
    /// An action: a warning.
    ModKindWarning = "Warning";
    /// A timeout.
    ModKindTimeout = "Timeout";
    /// A removed message.
    ModKindRemoval = "Message removed";
    /// Signed out.
    ModKindKick = "Logged out of every session";
    /// A ban.
    ModKindBan = "Ban";
    /// A newer action.
    ModKindOther = "Moderator action";
}
