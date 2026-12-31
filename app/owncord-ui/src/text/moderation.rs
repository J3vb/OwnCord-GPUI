//! The Moderation centre: reports, appeals and acting on a member.
//!
//! Ported from J3vb/OwnCord `Client/src/i18n/moderation.ts` and `reports.ts`
//! (AGPL-3.0).

keys! {
    /// The screen's title.
    ModTitle = "Moderation";
    /// Over the list of reports.
    ModIntro = "Reports sent to this server's moderators. Reports about you are never shown here, and reports you sent show no internal notes.";
    /// Over the list of appeals.
    ModAppealIntro = "Appeals members filed against moderator actions. Your own appeals are never shown here.";
    /// Under a report or an appeal in the list.
    ModRowSent = "Sent {date}";
    /// The same, for an appeal.
    ModRowFiled = "Filed {date}";
    /// A closed report in the list: acted on.
    ModRowActioned = "Closed: action taken";
    /// Closed without action.
    ModRowNoAction = "Closed: no action taken";
    /// Closed as reported before.
    ModRowDuplicate = "Closed: already reported";
    /// Closed because the account is gone.
    ModRowErased = "Closed: the reported account was deleted";
    /// How many reports the filter has.
    ModCountActive = "{count} reports open or in review";
    /// The same, for one.
    ModCountActiveOne = "{count} report open or in review";
    /// Reports nobody took.
    ModCountOpen = "{count} reports waiting for review";
    /// The same, for one.
    ModCountOpenOne = "{count} report waiting for review";
    /// Reports a moderator took.
    ModCountAssigned = "{count} reports in review";
    /// The same, for one.
    ModCountAssignedOne = "{count} report in review";
    /// Closed reports.
    ModCountClosed = "{count} closed reports";
    /// The same, for one.
    ModCountClosedOne = "{count} closed report";
    /// How many appeals the filter has.
    ModAppealCountActive = "{count} appeals open or in review";
    /// The same, for one.
    ModAppealCountActiveOne = "{count} appeal open or in review";
    /// Appeals nobody took.
    ModAppealCountOpen = "{count} appeals waiting for review";
    /// The same, for one.
    ModAppealCountOpenOne = "{count} appeal waiting for review";
    /// Appeals a moderator took.
    ModAppealCountAssigned = "{count} appeals in review";
    /// The same, for one.
    ModAppealCountAssignedOne = "{count} appeal in review";
    /// Decided appeals.
    ModAppealCountDecided = "{count} decided appeals";
    /// The same, for one.
    ModAppealCountDecidedOne = "{count} decided appeal";
    /// The heading over taking, noting and closing.
    ModReview = "Review";
    /// Over the reason of a warning.
    ModWarnLabel = "Warning reason, shown to the member";
    /// Sends the warning.
    ModWarnIssue = "Issue warning";
    /// Over the reason of a timeout.
    ModTimeoutLabel = "Timeout reason, shown to the member";
    /// Under it.
    ModReasonHint = "Optional, up to 500 characters.";
    /// Over the reason of a removal, sign-out or ban.
    ModEnforceLabel = "Reason for a removal, log-out or ban";
    /// Under it.
    ModEnforceHint = "Optional, up to 500 characters. Recorded with this report; the member sees the reason for a removal or ban.";
    /// Removes what was reported.
    ModRemoveReported = "Remove reported message";
    /// Signs the member out.
    ModKickEvery = "Log out of every session";
    /// Bans the member.
    ModBanMember = "Ban member";
    /// The reports tab.
    ModReports = "Reports";
    /// The appeals tab.
    ModAppeals = "Appeals";
    /// Before the filter.
    ModShow = "Show";
    /// A filter: not closed yet.
    ModFilterActive = "Open and in review";
    /// A filter: nobody took it.
    ModFilterOpen = "Waiting for review";
    /// A filter: a moderator took it.
    ModFilterAssigned = "In review";
    /// A filter: closed reports.
    ModFilterClosed = "Closed";
    /// A filter: decided appeals.
    ModFilterDecided = "Decided";
    /// Asks again.
    ModRetry = "Try again";
    /// A list or an item on its way.
    ModReportsLoading = "Loading reports…";
    /// "Loading appeals…".
    ModAppealsLoading = "Loading appeals…";
    /// "Loading report…".
    ModReportLoading = "Loading report…";
    /// "Loading appeal…".
    ModAppealLoading = "Loading appeal…";
    /// The user may not moderate any more.
    ModDenied = "You no longer have permission to moderate on this server.";
    /// The list of reports did not come.
    ModReportsFailed = "Couldn't load reports.";
    /// The list of appeals did not come.
    ModAppealsFailed = "Couldn't load appeals.";
    /// The open report did not come.
    ModReportFailed = "Couldn't load this report.";
    /// The open appeal did not come.
    ModAppealFailed = "Couldn't load this appeal.";
    /// The open report does not exist any more.
    ModReportGone = "This report is no longer available.";
    /// The open appeal does not exist any more.
    ModAppealGone = "This appeal is no longer available.";
    /// An item stays open outside the list.
    ModOutsideList = "Your change moved this report out of the current filter. It stays open here.";
    /// The same for an appeal.
    ModOutsideAppeals = "Your change moved this appeal out of the current filter. It stays open here.";
    /// The user's own appeal.
    ModAppealOwn = "You filed this appeal, so another moderator has to decide it.";

    /// What a report is about: a message.
    ModTargetMessage = "Message";
    /// A person.
    ModTargetUser = "User";
    /// A file.
    ModTargetFile = "Attachment";
    /// Something newer.
    ModTargetUnknown = "Something else";
    /// Why: spam.
    ModReasonSpam = "Spam";
    /// Why: harassment.
    ModReasonHarassment = "Harassment";
    /// Why: adult content without the label.
    ModReasonAdult = "Adult content that isn't marked as age-restricted";
    /// Why: illegal content.
    ModReasonIllegal = "Illegal content";
    /// Why: something else.
    ModReasonOther = "Something else";

    /// Ends it.
    ModLiftTimeout = "Lift timeout";
    /// The window that signs out: its title.
    ModKickTitle = "Log this member out of every session?";
    /// What it does.
    ModKickBody = "Every device they're signed in on is disconnected now. They can sign in again; to keep them out, ban them instead.";
    /// Its button.
    ModKickSend = "Log out";
    /// It worked: signed out.
    ModDoneKick = "Logged out of every session. They can sign in again.";
    /// It worked: the timeout ended.
    ModDoneLift = "Timeout lifted: they can send messages and react again.";
    /// Refused: rank or right.
    ModRefusedAct = "The server refused this action: your role doesn't allow it, or their role isn't below yours.";
    /// Refused: no timeout.
    ModRefusedLift = "There's no timeout to lift: it has ended or was already lifted.";
    /// Refused: the text or length.
    ModRefusedInvalid = "The server didn't accept this. Check the text for unusual characters.";
    /// Refused: too often.
    ModRefusedLimit = "Too many changes in a short time. Wait a moment and try again.";
    /// Nothing was changed.
    ModRefusedFailed = "Couldn't save this change. Try again.";
    /// It may have been changed.
    ModRefusedUnsure = "Couldn't confirm this action. Check the member list before trying again.";
    /// Refused: the member is gone.
    ModRefusedMember = "This member isn't on the server any more.";
    /// The entry of a member's menu that changes their nickname.
    ModNicknameItem = "Change Nickname";
    /// The window that changes a nickname: its title.
    ModNicknameTitle = "Change nickname for {name}";
    /// What it does.
    ModNicknameBody = "Everyone on this server will see this name instead of their own. Leave it empty or use Reset to remove it.";
    /// Over the field.
    ModNickname = "Nickname";
    /// The empty field.
    ModNicknameNone = "No nickname";
    /// Its button.
    ModNicknameSave = "Save";
    /// Takes it away.
    ModNicknameReset = "Reset";
    /// Too long.
    ModNicknameTooLong = "A nickname can have at most {max} characters.";
    /// Refused.
    ModNicknameInvalid = "The server didn't accept this nickname. It may be someone's username or have unusual characters.";
    /// It worked.
    ModNicknameChanged = "Changed the nickname of {username}.";
    /// It worked.
    ModNicknameRemoved = "Removed the nickname of {username}.";
    /// It worked.
    ModRoleAdded = "Added {role} to {name}";
    /// It worked.
    ModRoleRemoved = "Removed {role} from {name}";
    /// Refused: their only role.
    ModRoleLast = "A member must keep at least one role.";
    /// Refused: rank or right.
    ModRoleRefused = "The server refused this action: your role doesn't allow it, or their role isn't below yours.";
    /// A report's title: what and why.
    ModReportTitle = "{target} reported for {reason}";
    /// Under a report's title in the list.
    ModReportWho = "About {subject}, reported by {reporter}";
    /// An account that is not in the member list.
    ModUnknownAccount = "Unknown user";
    /// An account that was deleted.
    ModErasedAccount = "A deleted account";
    /// The user.
    ModYou = "You";
    /// A person by both names.
    ModBothNames = "{name} (@{username})";

    /// A short state in the list: nobody took it.
    ModStateOpen = "Waiting for review";
    /// A moderator took it.
    ModStateAssigned = "In review";
    /// A state this build does not know.
    ModStateUnknown = "Unknown";
    /// An appeal's state: the action stays.
    ModStateUpheld = "Upheld";
    /// The action was undone.
    ModStateOverturned = "Overturned";
    /// The member took it back.
    ModStateWithdrawn = "Withdrawn by the appellant";
    /// How a report ended.
    ModOutcomeActioned = "Action taken";
    /// How a report ended.
    ModOutcomeNoAction = "No action needed";
    /// How a report ended.
    ModOutcomeDuplicate = "Already reported";
    /// How a report ended.
    ModOutcomeErased = "The reported account was deleted";
    /// How a report ended, in the list.
    ModStateClosed = "Closed";

    /// A fact: who it is about.
    ModFactAbout = "About";
    /// Who sent it.
    ModFactReporter = "Reported by";
    /// Where it stands.
    ModFactStatus = "Status";
    /// Who took it.
    ModFactAssignee = "Assigned to";
    /// Nobody took it.
    ModFactNobody = "No one";
    /// When it was sent.
    ModFactSent = "Sent";
    /// When it was closed.
    ModFactClosed = "Closed";
    /// What the reporter wrote.
    ModReporterDetails = "Reporter's details";

    /// The window that warns: its title.
    ModWarnTitle = "Warn {name}";
    /// What it does.
    ModWarnBody = "The member sees this warning in their moderation record.";
    /// Its button.
    ModWarnSend = "Send warning";
    /// A warning without a reason.
    ModWarnReason = "Write a reason: a warning without one tells the member nothing.";
    /// The window that times out: its title.
    ModTimeOutTitle = "Time out {name}";
    /// What it does.
    ModTimeOutBody = "From 1 minute to 28 days. Until it ends they can't send messages or react. If they're in a voice channel where you can moderate voice, they're also server-muted there.";
    /// Over the lengths.
    ModLength = "Timeout length";
    /// How long a timeout is.
    ModSpanMinute = "1 minute";
    /// How long a timeout is.
    ModSpanMinutes = "{count} minutes";
    /// How long a timeout is.
    ModSpanHour = "1 hour";
    /// How long a timeout is.
    ModSpanHours = "{count} hours";
    /// How long a timeout is.
    ModSpanDay = "1 day";
    /// How long a timeout is.
    ModSpanDays = "{count} days";
    /// Another length.
    ModLengthOther = "Other";
    /// Its number.
    ModLengthNumber = "Number";
    /// Its unit.
    ModUnitMinutes = "Minutes";
    /// Its unit.
    ModUnitHours = "Hours";
    /// Its unit.
    ModUnitDays = "Days";
    /// It cannot be used.
    ModLengthInvalid = "Enter a whole number, for a length from 1 minute to 28 days.";
    /// The window that removes a message: its title.
    ModRemoveTitle = "Remove the reported message?";
    /// What it does.
    ModRemoveBody = "It's deleted on the server for everyone, not just hidden from you. You can't restore it.";
    /// Its button.
    ModRemoveSend = "Remove message";
    /// The window that bans: its title.
    ModBanTitle = "Ban {name}?";
    /// What it does.
    ModBanBody = "They are disconnected now and can't sign in until the ban ends or is lifted.";
    /// Over the reason.
    ModReason = "Warning reason, shown to the member";
    /// Over the reason for a timeout.
    ModReasonTimeout = "Timeout reason, shown to the member";
    /// Over the reason for signing out, which nobody but moderators sees.
    ModReasonKept = "Reason for a removal, log-out or ban";
    /// The empty reason field.
    ModReasonOptional = "Optional, up to 500 characters.";

    /// It worked: taken.
    ModDoneTake = "You're now reviewing this report.";
    /// An appeal is taken.
    ModAppealDoneTake = "You're now reviewing this appeal.";
    /// It worked: a note.
    ModDoneNote = "Note added.";
    /// It worked: closed.
    ModDoneClose = "Report closed. It is listed under Show: Closed, with its history.";
    /// It worked: warned.
    ModDoneWarn = "Warning issued. The member sees it now, or the next time they sign in.";
    /// It worked: timed out, also in voice.
    ModDoneTimeoutVoice = "Timed out for {length}: they can't send messages or react. They were also server-muted in their voice channel.";
    /// It worked: timed out.
    ModDoneTimeout = "Timed out for {length}: they can't send messages or react. Their voice wasn't changed: they weren't in a voice channel where you can moderate voice, or the mute didn't take effect.";
    /// It worked: removed.
    ModDoneRemove = "Message removed for everyone.";
    /// It worked: banned.
    ModDoneBan = "Member banned. They were disconnected and can't sign in until unbanned.";
    /// It worked: decided.
    ModDoneDecide = "Decision recorded. The status below is what the server saved.";

    /// Refused: taken by somebody else.
    ModRefusedTaken = "Another moderator took this report first.";
    /// An appeal was taken first, or it is over.
    ModAppealRefusedTaken = "Another moderator took this appeal first, or it was decided or withdrawn.";
    /// Refused: closed meanwhile.
    ModRefusedNote = "Your note wasn't saved: this report was closed.";
    /// Refused: closed meanwhile.
    ModRefusedClose = "This report was already closed by another moderator.";
    /// Refused: the user is part of the case.
    ModRefusedOwn = "You are part of this case, so another moderator has to handle it.";
    /// Refused: the message is gone.
    ModRefusedRemoved = "The reported message was already removed.";
    /// It may have been changed.
    ModUnconfirmed = "Couldn't confirm this action. Check the history before trying again.";
    /// Refused: the appeal changed.
    ModRefusedDecide = "Nothing was recorded: this appeal changed first. Another moderator took or decided it, or the appellant withdrew it.";
    /// Refused: it could not be undone.
    ModRefusedReversal = "Nothing was recorded: the server couldn't reverse the action, so the decision was not saved. Try again later.";

    /// An appeal in the list.
    ModAppealFrom = "Appeal from {name}";
    /// An appeal's title.
    ModAppealTitle = "Appeal: {kind}";
    /// Who appeals.
    ModAppealBy = "Filed by";
    /// Who decided it.
    ModAppealDecidedBy = "Decided by";
    /// When it was decided.
    ModAppealDecidedAt = "Decided";
    /// The heading over the action.
    ModAppealAction = "Appealed action";
    /// Who took it.
    ModAppealActionBy = "Issued by";
    /// When.
    ModAppealActionAt = "Issued";
    /// Why.
    ModAppealActionReason = "Reason";
    /// No reason.
    ModAppealNoReason = "No reason given";
    /// Its end.
    ModAppealUntil = "Until";
    /// When it was taken back.
    ModAppealLifted = "Lifted";
    /// When a warning was acknowledged.
    ModAppealSeen = "Acknowledged";
    /// The heading over the statement.
    ModAppealStatement = "Appellant's statement";
    /// No statement.
    ModAppealNoStatement = "The appellant didn't add a statement.";
    /// Opens the report behind it.
    ModAppealOpenReport = "Open the report";
    /// The heading over the decision.
    ModAppealDecision = "Decision";
    /// Nobody took it.
    ModAppealTakeHint = "No one is reviewing this appeal yet. Take it to decide it.";
    /// Takes it.
    ModAppealTake = "Take this appeal";
    /// Somebody else took it.
    ModAppealTakenHint = "Another moderator is reviewing this appeal. Only they can decide it here.";
    /// The user took the action.
    ModAppealOwnAction = "You issued this action. The server lets you take or decide its appeal only when no other moderator can, and records it when you do.";
    /// A decision: the action stays.
    ModUphold = "Uphold (the action stands)";
    /// A decision: it is undone.
    ModOverturn = "Overturn (reverse the action)";
    /// What an overturn does to a timeout.
    ModOverturnTimeout = "Overturning lifts the timeout if it is still running.";
    /// To a ban.
    ModOverturnBan = "Overturning lifts the ban, unless a later ban replaced it.";
    /// To a warning.
    ModOverturnWarning = "Overturning clears the warning from the member's notices. It stays in the record.";
    /// To a removed message.
    ModOverturnRemoval = "Overturning a removal is recorded only: the removed message isn't restored.";
    /// The empty note field of a decision.
    ModDecisionNote = "Note to the appellant";
    /// Decides it.
    ModDecide = "Record decision";
    /// Under it.
    ModDecideHint = "A decision is final: it can't be changed and the appeal can't be reopened.";
    /// Nothing is picked.
    ModDecidePick = "Choose uphold or overturn first.";
    /// It was upheld.
    ModUpheld = "Upheld: the action stands.";
    /// It was overturned.
    ModOverturned = "Overturned.";
    /// It was withdrawn.
    ModWithdrawn = "The appellant withdrew this appeal. It can't be decided.";
    /// The note the member got.
    ModDecisionSent = "Note sent to the appellant";
    /// The member got none.
    ModDecisionNoNote = "No note was sent to the appellant.";

    /// The window that bans a member outside a report: what it does.
    ModBanMemberBody = "They are disconnected now and can't sign in until the ban ends or is lifted.";
    /// Over the lengths of a ban.
    ModBanLength = "Ban length";
    /// A ban for good.
    ModBanForever = "Forever";
    /// A length.
    ModBan1h = "1 hour";
    /// A length.
    ModBan1d = "1 day";
    /// A length.
    ModBan7d = "7 days";
    /// A length.
    ModBan30d = "30 days";
    /// Over the reason.
    ModBanReason = "Reason (optional, they see it once the ban ends)";
    /// Over what is deleted.
    ModBanDelete = "Also delete their recent messages (can't be undone)";
    /// Nothing.
    ModBanKeep = "Don't delete any";
    /// How far back.
    ModBanDelete1h = "Previous hour";
    /// How far back.
    ModBanDelete6h = "Previous 6 hours";
    /// How far back.
    ModBanDelete12h = "Previous 12 hours";
    /// How far back.
    ModBanDelete24h = "Previous 24 hours";
    /// How far back.
    ModBanDelete3d = "Previous 3 days";
    /// How far back.
    ModBanDelete7d = "Previous 7 days";
    /// Goes on deleting.
    ModBanRetry = "Retry";
    /// It worked.
    ModBanned = "Banned {name}";
    /// It worked, with the messages.
    ModBannedDeleted = "Banned {name} and deleted {count} messages";
    /// The same with one.
    ModBannedDeletedOne = "Banned {name} and deleted {count} message";
    /// The same when nobody knows how many.
    ModBannedDeletedAll = "Banned {name} and deleted their recent messages.";
    /// The server cannot delete along with a ban.
    ModBannedKept = "Banned {name}. This server cannot delete message history, so their messages were kept.";
    /// The deletion stopped early.
    ModBanPart = "{name} is banned, but only {count} messages have been deleted so far. Retry to delete the rest.";
    /// The same with one.
    ModBanPartOne = "{name} is banned, but only {count} message has been deleted so far. Retry to delete the rest.";
    /// The same when nobody knows how many.
    ModBanPartSome = "{name} is banned, but not all of their messages have been deleted so far. Retry to delete the rest.";
    /// Closed before the rest was deleted.
    ModBanStopped = "{name} is banned. Only {count} messages were deleted before the dialog closed.";
    /// The same with one.
    ModBanStoppedOne = "{name} is banned. Only {count} message was deleted before the dialog closed.";
    /// The same when nobody knows how many.
    ModBanStoppedSome = "{name} is banned. Not all of their messages were deleted before the dialog closed.";
    /// Closed without an answer.
    ModBanUnconfirmed = "Could not confirm that {name} was banned. Check the member list before trying again.";
    /// Too late to go on.
    ModBanRetryOver = "Too much time has passed to continue the deletion. Check the fields and ban again.";
    /// It worked: the ban is lifted.
    ModUnbanned = "Unbanned {name}";
    /// The window that deletes a channel's newest messages: its title.
    ModPurgeTitle = "Purge messages in {channel}";
    /// What it does.
    ModPurgeBody = "Deletes the newest {min}\u{2013}{max} messages for everyone. This can't be undone.";
    /// Over the field.
    ModPurgeCount = "How many messages (1 to {max})";
    /// No number, or one out of reach.
    ModPurgeInvalid = "Enter a number from 1 to {max}.";
    /// Its button.
    ModPurgeSend = "Confirm Purge";
    /// It worked.
    ModPurged = "Purged {count} messages from #{channel}";
    /// The same with one.
    ModPurgedOne = "Purged {count} message from #{channel}";
    /// There was nothing.
    ModPurgedNone = "No messages to purge in #{channel}";
    /// The right is gone.
    ModPurgeRefused = "You can't delete messages in this channel any more.";
    /// The channel is gone.
    ModPurgeGone = "This channel no longer exists.";
    /// The answer got lost.
    ModPurgeUnconfirmed = "Couldn't confirm this. Look at the channel before you try again: the messages may be gone already.";
    /// It did not work.
    ModPurgeFailed = "Failed to purge messages";
}
