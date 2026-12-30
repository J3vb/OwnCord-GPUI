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
    ModLoading = "Loading…";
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
    ModOutsideList = "Your change moved this out of the current filter. It stays open here.";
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

    /// Signs them out.
    ModKick = "Sign out everywhere";
    /// Ends it.
    ModLiftTimeout = "End the timeout";
    /// The window that signs out: its title.
    ModKickTitle = "Sign {name} out everywhere?";
    /// What it does.
    ModKickBody = "Every device they are signed in on is disconnected now. They can sign in again.";
    /// Its button.
    ModKickSend = "Sign out";
    /// It worked: signed out.
    ModDoneKick = "Signed out everywhere. They can sign in again.";
    /// It worked: the timeout ended.
    ModDoneLift = "The timeout is over: they can send messages again.";
    /// Refused: rank or right.
    ModRefusedAct = "The server refused this: your role doesn't allow it, or their role isn't below yours.";
    /// Refused: no timeout.
    ModRefusedLift = "There is no timeout to end: it is already over.";
    /// Refused: the text or length.
    ModRefusedInvalid = "The server didn't accept this. Check the text for unusual characters.";
    /// Refused: too often.
    ModRefusedLimit = "Too many changes in a short time. Wait a moment and try again.";
    /// Nothing was changed.
    ModRefusedFailed = "Couldn't save this change. Try again.";
    /// It may have been changed.
    ModRefusedUnsure = "Couldn't confirm this change. Look at the member list before you try again.";
    /// Refused: the member is gone.
    ModRefusedMember = "This member isn't on the server any more.";
    /// The entry of a member's menu that changes their nickname.
    ModNicknameItem = "Change nickname";
    /// The window that changes a nickname: its title.
    ModNicknameTitle = "Change nickname for {name}";
    /// What it does.
    ModNicknameBody = "Everyone on this server sees this name instead of their own. Leave it empty or use Reset to remove it.";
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
    ModNicknameChanged = "Nickname changed.";
    /// It worked.
    ModNicknameRemoved = "Nickname removed.";
    /// It worked.
    ModRoleAdded = "Added {role} to {name}.";
    /// It worked.
    ModRoleRemoved = "Removed {role} from {name}.";
    /// Refused: their only role.
    ModRoleLast = "This is their only role: a member keeps at least one.";
    /// Refused: rank or right.
    ModRoleRefused = "The server refused this: the role or the member isn't below your own role, or it has rights you don't have.";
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
    ModStateWithdrawn = "Withdrawn";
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
    ModReporterDetails = "What the reporter wrote";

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

    /// The window that warns: its title.
    ModWarnTitle = "Warn {name}";
    /// What it does.
    ModWarnBody = "They see the warning now, or the next time they sign in.";
    /// Its button.
    ModWarnSend = "Send warning";
    /// A warning without a reason.
    ModWarnReason = "Write a reason: a warning without one tells the member nothing.";
    /// The window that times out: its title.
    ModTimeOutTitle = "Time out {name}";
    /// What it does.
    ModTimeOutBody = "They can't send messages or react until it ends. If they are in a voice channel where you can moderate voice, they are also muted there.";
    /// Over the lengths.
    ModLength = "Length";
    /// A length.
    ModLength60s = "1 minute";
    /// A length.
    ModLength5m = "5 minutes";
    /// A length.
    ModLength10m = "10 minutes";
    /// A length.
    ModLength1h = "1 hour";
    /// A length.
    ModLength1d = "1 day";
    /// A length.
    ModLength1w = "1 week";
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
    ModRemoveBody = "It is deleted for everyone. You can't bring it back.";
    /// Its button.
    ModRemoveSend = "Remove message";
    /// The window that bans: its title.
    ModBanTitle = "Ban {name}?";
    /// What it does.
    ModBanBody = "They are disconnected now and can't sign in until the ban is lifted.";
    /// Over the reason.
    ModReason = "Reason, shown to the member";
    /// Over the reason for signing out, which nobody but moderators sees.
    ModReasonKept = "Reason, kept with the report";
    /// The empty reason field.
    ModReasonOptional = "Optional";

    /// It worked: taken.
    ModDoneTake = "You are reviewing this now.";
    /// It worked: a note.
    ModDoneNote = "Note added.";
    /// It worked: closed.
    ModDoneClose = "Report closed.";
    /// It worked: warned.
    ModDoneWarn = "Warning sent.";
    /// It worked: timed out, also in voice.
    ModDoneTimeoutVoice = "Timed out. They are also muted in their voice channel.";
    /// It worked: timed out.
    ModDoneTimeout = "Timed out. Their voice was not changed: they are not in a voice channel where you can mute them.";
    /// It worked: removed.
    ModDoneRemove = "Message removed for everyone.";
    /// It worked: banned.
    ModDoneBan = "Banned. They can't sign in until the ban is lifted.";
    /// It worked: decided.
    ModDoneDecide = "Decision saved.";

    /// Refused: taken by somebody else.
    ModRefusedTaken = "Another moderator was first. This is how it stands now.";
    /// Refused: closed meanwhile.
    ModRefusedNote = "Your note was not saved: this report changed meanwhile.";
    /// Refused: closed meanwhile.
    ModRefusedClose = "Nothing was changed: another moderator changed this report first.";
    /// Refused: the user is part of the case.
    ModRefusedOwn = "You are part of this case, so another moderator has to handle it.";
    /// Refused: the message is gone.
    ModRefusedRemoved = "That message was already removed.";
    /// It may have been changed.
    ModUnconfirmed = "Couldn't confirm this change. Check the history before you try again.";
    /// Refused: the appeal changed.
    ModRefusedDecide = "Nothing was saved: this appeal changed first. Another moderator took or decided it, or the member withdrew it.";
    /// Refused: it could not be undone.
    ModRefusedReversal = "Nothing was saved: the server couldn't undo the action. Try again later.";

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
    ModAppealAction = "The action";
    /// Who took it.
    ModAppealActionBy = "Done by";
    /// When.
    ModAppealActionAt = "When";
    /// Why.
    ModAppealActionReason = "Reason";
    /// No reason.
    ModAppealNoReason = "No reason given";
    /// Its end.
    ModAppealUntil = "Until";
    /// When it was taken back.
    ModAppealLifted = "Ended early";
    /// When a warning was acknowledged.
    ModAppealSeen = "Acknowledged";
    /// The heading over the statement.
    ModAppealStatement = "What the member wrote";
    /// No statement.
    ModAppealNoStatement = "The member didn't write anything.";
    /// Opens the report behind it.
    ModAppealOpenReport = "Open the report";
    /// The heading over the decision.
    ModAppealDecision = "Decision";
    /// Nobody took it.
    ModAppealTakeHint = "No one is reviewing this appeal yet. Take it to decide it.";
    /// Takes it.
    ModAppealTake = "Take this appeal";
    /// Somebody else took it.
    ModAppealTakenHint = "Another moderator is reviewing this appeal. Only they can decide it.";
    /// The user took the action.
    ModAppealOwnAction = "This was your own action. You can decide the appeal only when no other moderator can.";
    /// A decision: the action stays.
    ModUphold = "Uphold: the action stays";
    /// A decision: it is undone.
    ModOverturn = "Overturn: undo the action";
    /// What an overturn does to a timeout.
    ModOverturnTimeout = "Overturning ends the timeout if it is still running.";
    /// To a ban.
    ModOverturnBan = "Overturning lifts the ban, unless a later ban replaced it.";
    /// To a warning.
    ModOverturnWarning = "Overturning clears the warning. It stays in the history.";
    /// To a removed message.
    ModOverturnRemoval = "Overturning is only noted: the removed message does not come back.";
    /// The empty note field of a decision.
    ModDecisionNote = "Note to the member, optional";
    /// Decides it.
    ModDecide = "Save decision";
    /// Under it.
    ModDecideHint = "A decision is final. The member sees it with your note, never who decided.";
    /// Nothing is picked.
    ModDecidePick = "Choose uphold or overturn first.";
    /// It was upheld.
    ModUpheld = "Upheld: the action stays.";
    /// It was overturned.
    ModOverturned = "Overturned.";
    /// It was withdrawn.
    ModWithdrawn = "The member withdrew this appeal. It can't be decided.";
    /// The note the member got.
    ModDecisionSent = "Note to the member: {note}";
    /// The member got none.
    ModDecisionNoNote = "The member got no note.";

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
    ModBanReason = "Reason, shown to the member once the ban ends";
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
    ModBanned = "Banned {name}.";
    /// It worked, with the messages.
    ModBannedDeleted = "Banned {name} and deleted {count} messages.";
    /// The same with one.
    ModBannedDeletedOne = "Banned {name} and deleted {count} message.";
    /// The same when nobody knows how many.
    ModBannedDeletedAll = "Banned {name} and deleted their recent messages.";
    /// The server cannot delete along with a ban.
    ModBannedKept = "Banned {name}. This server can't delete message history, so their messages were kept.";
    /// The deletion stopped early.
    ModBanPart = "{name} is banned, but only {count} messages have been deleted so far. Retry to delete the rest.";
    /// The same with one.
    ModBanPartOne = "{name} is banned, but only {count} message has been deleted so far. Retry to delete the rest.";
    /// The same when nobody knows how many.
    ModBanPartSome = "{name} is banned, but not all of their messages have been deleted yet. Retry to delete the rest.";
    /// Closed before the rest was deleted.
    ModBanStopped = "{name} is banned. Only {count} messages were deleted before the window closed.";
    /// The same with one.
    ModBanStoppedOne = "{name} is banned. Only {count} message was deleted before the window closed.";
    /// The same when nobody knows how many.
    ModBanStoppedSome = "{name} is banned. Not all of their messages were deleted before the window closed.";
    /// Closed without an answer.
    ModBanUnconfirmed = "Couldn't confirm that {name} was banned. Check the member list before you try again.";
    /// Too late to go on.
    ModBanRetryOver = "Too much time has passed to go on deleting. Check the fields and ban again.";
    /// It worked: the ban is lifted.
    ModUnbanned = "Unbanned {name}.";
    /// The window that deletes a channel's newest messages: its title.
    ModPurgeTitle = "Purge messages in {channel}";
    /// What it does.
    ModPurgeBody = "Deletes the newest messages of this channel for everyone. This can't be undone.";
    /// Over the field.
    ModPurgeCount = "How many messages (1 to {max})";
    /// No number, or one out of reach.
    ModPurgeInvalid = "Enter a number from 1 to {max}.";
    /// Its button.
    ModPurgeSend = "Purge messages";
    /// It worked.
    ModPurged = "Purged {count} messages from {channel}.";
    /// The same with one.
    ModPurgedOne = "Purged 1 message from {channel}.";
    /// There was nothing.
    ModPurgedNone = "There are no messages to purge in {channel}.";
    /// The right is gone.
    ModPurgeRefused = "You can't delete messages in this channel any more.";
    /// The channel is gone.
    ModPurgeGone = "This channel no longer exists.";
    /// The answer got lost.
    ModPurgeUnconfirmed = "Couldn't confirm this. Look at the channel before you try again: the messages may be gone already.";
    /// It did not work.
    ModPurgeFailed = "The messages weren't deleted. Try again.";
}
