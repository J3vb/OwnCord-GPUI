//! The Moderation Center: reports, appeals and acting on a member.
//!
//! Ported from J3vb/OwnCord `Client/src/i18n/moderation.ts` and `reports.ts`
//! (AGPL-3.0).

keys! {
    /// What a report is about: a message.
    ModTargetMessage = "Message";
    /// A person.
    ModTargetUser = "Person";
    /// A file.
    ModTargetFile = "File";
    /// Something newer.
    ModTargetUnknown = "Something else";
    /// Why: spam.
    ModReasonSpam = "Spam";
    /// Why: harassment.
    ModReasonHarassment = "Harassment";
    /// Why: adult content without the label.
    ModReasonAdult = "Adult content without a label";
    /// Why: illegal content.
    ModReasonIllegal = "Illegal content";
    /// Why: something else.
    ModReasonOther = "Other";

    /// Signs them out.
    ModKick = "Log out everywhere";
    /// Ends it.
    ModLiftTimeout = "End the timeout";
    /// The window that signs out: its title.
    ModKickTitle = "Log {name} out everywhere?";
    /// What it does.
    ModKickBody = "Every device they are signed in on is disconnected now. They can sign in again.";
    /// Its button.
    ModKickSend = "Log out";
    /// It worked: signed out.
    ModDoneKick = "Logged out everywhere. They can sign in again.";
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
    ModReportTitle = "{target} · {reason}";
    /// An action: a warning.
    ModKindWarning = "Warning";
    /// A timeout.
    ModKindTimeout = "Timeout";
    /// A removed message.
    ModKindRemoval = "Message removed";
    /// Signed out.
    ModKindKick = "Logged out everywhere";
    /// A ban.
    ModKindBan = "Ban";
    /// A newer action.
    ModKindOther = "Moderator action";
}
