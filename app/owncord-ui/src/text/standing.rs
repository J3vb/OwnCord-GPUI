//! The user's own account standing, appeals and reports, and reporting.
//!
//! Ported from J3vb/OwnCord `Client/src/i18n/safety.ts`, `appeals.ts` and
//! `reports.ts` (AGPL-3.0).

keys! {
    /// The section with the state of the account.
    StandHeading = "Account standing";
    /// No restriction.
    StandGood = "Your account is in good standing.";
    /// A timeout runs.
    StandTimedOut = "1 active restriction: timed out until {time}. You can't send messages or react until then.";
    /// The section with what moderators did.
    StandHistory = "Moderation history";
    /// Under its rows.
    StandHistoryHint = "Only you see this. Moderators, reporters and internal notes are never shown.";
    /// On its way.
    StandLoading = "Loading…";
    /// It did not come.
    StandHistoryFailed = "Couldn't load your moderation history.";
    /// The appeals did not come.
    StandAppealsFailed = "Couldn't load the details of your appeals.";
    /// The reports did not come.
    StandReportsFailed = "Couldn't load your reports.";
    /// Asks again.
    StandRetry = "Retry";
    /// No rows.
    StandHistoryNone = "Nothing to show.";
    /// A row's reason.
    StandReason = "Reason: {reason}";
    /// A row without one.
    StandNoReason = "No reason was given.";
    /// A warning's state.
    StandAcknowledged = "Acknowledged";
    /// A warning's state.
    StandNotAcknowledged = "Not yet acknowledged";
    /// A running timeout or ban.
    StandActiveUntil = "Active until {time}";
    /// One that was undone.
    StandLifted = "Lifted {time}";
    /// One that is over.
    StandEnded = "Ended {time}";
    /// Opens the appeal window.
    StandAppeal = "Appeal";
    /// An appeal's state.
    StandAppealOpen = "Your appeal is waiting for review";
    /// An appeal's state.
    StandAppealAssigned = "Your appeal is under review";
    /// An appeal's state.
    StandAppealUpheld = "Your appeal was decided: the action stays";
    /// An appeal's state.
    StandAppealOverturned = "Your appeal was decided: the action is undone";
    /// An appeal's state.
    StandAppealWithdrawn = "You withdrew your appeal";
    /// An appeal's state this build does not know.
    StandAppealUnknown = "You appealed this";
    /// When it was sent.
    StandAppealFiled = "Filed {time}. You see the decision and a note here.";
    /// When it was sent, once it is over.
    StandAppealFiledShort = "Filed {time}";
    /// When it was decided.
    StandAppealDecided = "Decided {time}";
    /// What the moderators answered.
    StandAppealNote = "Moderator's note: {note}";
    /// A removal was overturned.
    StandAppealRemoval = "The removed message does not come back.";
    /// The action of an appeal is erased.
    StandAppealErased = "The action this appeal was about no longer exists.";
    /// Takes an appeal back.
    StandWithdraw = "Withdraw";
    /// Before it is taken back.
    StandWithdrawTitle = "Withdraw your appeal?";
    /// What it means.
    StandWithdrawBody = "You can't appeal this action again after withdrawing.";
    /// Does it.
    StandWithdrawSend = "Withdraw appeal";
    /// It did not work.
    StandWithdrawFailed = "Your appeal wasn't withdrawn. Try again.";
    /// It was decided meanwhile.
    StandWithdrawClosed = "This appeal can no longer be withdrawn.";
    /// The appeal window's title.
    StandAppealTitle = "Appeal: {kind}, {time}";
    /// The rules.
    StandAppealRules = "Your appeal goes only to this server's moderators. You can appeal each action once, and file up to 3 appeals in 24 hours.";
    /// The empty field.
    StandAppealBody = "Why should the moderators reconsider this? (optional)";
    /// Sends it.
    StandAppealSend = "Send appeal";
    /// It was appealed before.
    StandAppealTwice = "An appeal against this action already exists.";
    /// Too many.
    StandAppealLimit = "You've filed 3 appeals in the last 24 hours. Try again later.";
    /// The action is gone.
    StandAppealGone = "This action can't be appealed any more.";
    /// The text is too long.
    StandAppealTooLong = "Your appeal is too long to send. Shorten it and try again.";
    /// It may have arrived.
    StandAppealUnconfirmed = "The connection dropped, so your appeal may have been sent. Check your moderation history before you try again.";
    /// It did not work.
    StandAppealFailed = "Your appeal wasn't sent. Try again.";
    /// The section with the user's reports.
    StandReports = "My reports";
    /// Under its rows.
    StandReportsHint = "Reports you sent to this server's moderators. Only you can see this list.";
    /// No rows.
    StandReportsNone = "You haven't reported anything on this server.";
    /// A report's state.
    StandReportOpen = "Waiting for review";
    /// A report's state.
    StandReportAssigned = "In review";
    /// A report's state.
    StandReportActioned = "Closed: action taken";
    /// A report's state.
    StandReportNoAction = "Closed: no action taken";
    /// A report's state.
    StandReportDuplicate = "Closed: already reported";
    /// A report's state.
    StandReportErased = "Closed: the reported account was deleted";
    /// A report's state this build does not know.
    StandReportClosed = "Closed";
    /// The bar with a warning.
    NoticeTitle = "Warning from the moderators";
    /// The same with several servers signed in.
    NoticeTitleOn = "Warning from the moderators of {server}";
    /// A timeout started.
    NoticeTimedOut = "You're timed out until {time}.";
    /// The same with several servers signed in.
    NoticeTimedOutOn = "You're timed out on {server} until {time}.";
    /// When it was given.
    NoticeIssued = "Issued {time}";
    /// The user has read it.
    NoticeAcknowledge = "Acknowledge";
    /// On its way.
    NoticeAcknowledging = "Acknowledging…";
    /// It did not arrive.
    NoticeRefused = "Your acknowledgement wasn't recorded. Try again.";
    /// Opens the user's own standing.
    NoticeView = "View in settings";
    /// Many new accounts joined in a short time.
    AlarmTitle = "Join alarm: {count} new members joined in {window}";
    /// The same with several servers signed in.
    AlarmTitleOn = "Join alarm on {server}: {count} new members joined in {window}";
    /// The time they joined in.
    AlarmMinute = "1 minute";
    /// The time they joined in.
    AlarmMinutes = "{count} minutes";
    /// New accounts are refused.
    AlarmLocked = "Lockdown is on: sign-ups and invite codes are paused.";
    /// Refuses new accounts for a while.
    AlarmLock = "Lock down for 1 hour";
    /// On its way.
    AlarmLocking = "Locking down…";
    /// It did not work.
    AlarmLockFailed = "Couldn't turn on the lockdown. Try again.";
    /// The answer never came.
    AlarmLockUnconfirmed = "Couldn't confirm the lockdown. It may be on already.";
    /// Opens the server's page with its members.
    AlarmReview = "Review new members";
    /// Takes the alarm away.
    AlarmDismiss = "Dismiss";
    /// Asks before the Moderation Center drops what was typed in it.
    ModUnsentTitle = "Discard what you typed?";
    /// Under that.
    ModUnsentBody = "It was not sent, and it is gone when you close this.";
    /// Under a note for a report that moved on before the note was added.
    ModUnsentNote = "This note was not saved, and you can't add it to this report any more. You can still copy it.";
    /// The same for the text of a decision.
    ModUnsentDecision = "This text was not sent, and you can't decide this appeal any more. You can still copy it.";
    /// "alex for 7 days": who, in the line that says they are banned.
    ModBannedFor = "{name} for {length}";
    /// The window that reports a message.
    ReportMessageTitle = "Report message";
    /// The window that reports a member.
    ReportPersonTitle = "Report {name}";
    /// Who reads it.
    ReportPrivacy = "Your report goes only to this server's moderators. The person you report is not told who reported them.";
    /// The choice between a message and its files.
    ReportWhat = "What are you reporting?";
    /// The message itself.
    ReportThisMessage = "This message";
    /// A file in it.
    ReportFile = "The attachment {name}";
    /// The choice of a reason.
    ReportReasonLabel = "Reason";
    /// The empty field.
    ReportDetail = "Details (optional)";
    /// Sends it.
    ReportSend = "Send report";
    /// It arrived.
    ReportSent = "Report sent. You can follow it in Settings > Privacy & safety.";
    /// No reason picked.
    ReportNoReason = "Choose a reason.";
    /// The details are too long.
    ReportTooLong = "Details can be at most {max} characters.";
    /// There is one already.
    ReportTwice =
        "You already have an open report about this. You can follow it in Settings > Privacy & safety.";
    /// Too many.
    ReportLimit = "You've sent too many reports. Try again in a few minutes.";
    /// It is gone.
    ReportGone = "This can't be reported: it was deleted, or you can no longer see it.";
    /// Refused.
    ReportInvalid = "The server refused this report. Check the details and try again.";
    /// It may have arrived.
    ReportUnconfirmed =
        "The connection dropped, so your report may have been sent. Check My reports in Settings > Privacy & safety before you try again.";
    /// It did not work.
    ReportFailed = "Couldn't send the report. Check your connection and try again.";
}
