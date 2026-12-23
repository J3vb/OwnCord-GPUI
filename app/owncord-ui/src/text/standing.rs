//! Reporting something to a server's moderators.
//!
//! Ported from J3vb/OwnCord `Client/src/i18n/reports.ts` (AGPL-3.0).

keys! {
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
    ReportSent = "Report sent to this server's moderators.";
    /// No reason picked.
    ReportNoReason = "Choose a reason.";
    /// The details are too long.
    ReportTooLong = "Details can be at most {max} characters.";
    /// There is one already.
    ReportTwice = "You already have an open report about this.";
    /// Too many.
    ReportLimit = "You've sent too many reports. Try again in a few minutes.";
    /// It is gone.
    ReportGone = "This can't be reported: it was deleted, or you can no longer see it.";
    /// Refused.
    ReportInvalid = "The server refused this report. Check the details and try again.";
    /// It may have arrived.
    ReportUnconfirmed = "The connection dropped, so your report may have been sent. You can try again: the server keeps one open report about this.";
    /// It did not work.
    ReportFailed = "Couldn't send the report. Check your connection and try again.";
}
