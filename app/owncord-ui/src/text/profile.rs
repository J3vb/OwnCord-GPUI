//! Profile, account, sign-in security and privacy.

keys! {
    /// "Log out" (status menu, the confirm's title and button).
    LogOut = "Log out";
    /// "Are you sure you want to log out of {server}?"
    LogOutBody = "Are you sure you want to log out of {server}?";
    /// What a log out forgets on this PC.
    LogOutForgets =
        "This also forgets the saved password and turns off Auto connect for this account on this PC.";
    /// "Edit Profile" (the menu under your own name).
    EditProfile = "Edit Profile";
    /// The same in Settings.
    SettingsEditProfile = "Edit profile";
    /// "Profile".
    ProfileHeading = "Profile";
    /// "Display name".
    ProfileDisplayName = "Display name";
    /// "Shown instead of your username".
    ProfileDisplayNamePlaceholder = "Shown instead of your username";
    /// "About me".
    ProfileAbout = "About me";
    /// "A little about you".
    ProfileAboutPlaceholder = "A little about you";
    /// "Banner color".
    ProfileBannerColour = "Banner color";
    /// "No colour".
    ProfileBannerNone = "Clear color";
    /// "Save profile".
    ProfileSave = "Save profile";
    /// "Profile saved.".
    ProfileSaved = "Profile saved.";
    /// "Couldn't save your profile. Your changes are still here. Try again.".
    ProfileSaveFailed = "Failed to save profile.";
    /// "You can't change your display name while you are timed out.".
    ProfileTimedOut = "You can't change your display name while you are timed out.";
    /// "Too many changes. Try again in a minute.".
    ProfileRateLimited = "Too many changes. Try again in a minute.";
    /// "The server did not accept this profile. Check the fields and try again.".
    ProfileRejected = "The server did not accept this profile. Check the fields and try again.";
    /// "Your profile can't be saved until the connection is back.".
    ProfileUnavailable = "Your profile can't be saved until the connection is back.";
    /// "A display name can be at most 32 characters.".
    ProfileNameTooLong = "Display name must be at most 32 characters.";
    /// "This display name has characters that aren't allowed.".
    ProfileNameBadChars = "This display name has characters that aren't allowed.";
    /// "About me can be at most 300 characters.".
    ProfileAboutTooLong = "About me can be at most 300 characters.";
    /// "{count} / {max}".
    ProfileCounter = "{count} / {max}";
    /// "@{username}".
    ProfileHandle = "@{username}";
    /// Picks another profile picture, banner or group icon.
    PictureChange = "Change avatar";
    /// Takes the profile picture away.
    PictureRemove = "Remove avatar";
    /// Takes the banner away.
    PictureRemoveBanner = "Remove banner";
    /// The banner's row: picks a picture for it.
    PictureChangeBanner = "Upload banner";
    /// The title of the window that cuts a picture.
    PictureChoose = "Choose what shows";
    /// How that window works.
    CropHelp = "Drag the picture, zoom with the slider or the wheel";
    /// That window's main button.
    PictureUse = "Use picture";
    /// The file could not be read.
    PictureUnreadable = "That file could not be read as an image.";
    /// The file is no picture this client opens.
    PictureNotImage = "Choose a PNG, JPEG, WebP or GIF picture.";
    /// The picture is over what this client opens.
    PictureTooLarge = "That picture is too large to open.";
    /// A moving picture is not cut, so it has to fit.
    PictureMovingTooLarge =
        "A moving picture can be at most {width} x {height} pixels and {mb} MB.";
    /// The server stores no pictures.
    PictureOff = "Pictures are turned off on this server.";
    /// Any other refusal of an upload.
    PictureFailed = "Couldn't upload the picture. Try again.";
    /// Any other refusal of a removal.
    PictureRemoveFailed = "Couldn't remove the picture. It is still there. Try again.";
    /// The new profile picture is up.
    AvatarUpdated = "Avatar updated";
    /// The profile picture is gone.
    AvatarRemoved = "Avatar removed";
    /// The new banner is up.
    BannerUpdated = "Banner updated";
    /// The banner is gone.
    BannerRemoved = "Banner removed";
    /// The group's new icon is up.
    GroupIconSet = "Group icon updated";
    /// The group's icon is gone.
    GroupIconGone = "Group icon removed";
    /// "Unsaved changes".
    UnsavedTitle = "Unsaved changes";
    /// "Your profile has changes that are not saved yet.".
    UnsavedBody = "Your profile changes have not been saved. Discard them?";
    /// "Keep editing".
    KeepEditing = "Keep editing";
    /// "Discard".
    Discard = "Discard";
    /// "Edit".
    AccountNameEdit = "Edit";
    /// "Save".
    AccountNameSave = "Save";
    /// "New username".
    AccountNameNew = "New username";
    /// "2 to 32 characters: letters, digits, '_', '.' and '-'.".
    AccountNameHint = "2\u{2013}32 characters: letters, digits, _ . and -. Start with a letter or digit.";
    /// "Username must be 2 to 32 characters.".
    AccountNameLength = "Username must be 2\u{2013}32 characters.";
    /// "Username is reserved.".
    AccountNameReserved = "Username is reserved.";
    /// "Username must not contain invisible characters.".
    AccountNameInvisible = "Username must not contain invisible characters.";
    /// "Username must start with a letter or digit.".
    AccountNameStart = "Username must start with a letter or digit.";
    /// "Username may only contain letters, digits, '_', '.' and '-'.".
    AccountNameChars = "Username may only contain letters, digits, '_', '.' and '-'.";
    /// "Username has a combining mark that does not follow a letter.".
    AccountNameMark = "Username has a combining mark that does not follow a letter.";
    /// "Username must not stack more than 2 combining marks.".
    AccountNameMarks = "Username must not stack more than 2 combining marks.";
    /// "That username is already taken.".
    AccountNameTaken = "That username is already taken.";
    /// "The server did not accept that username.".
    AccountNameRefused = "Failed to update username.";
    /// "Username changed. Sign in with it from now on.".
    AccountNameChanged = "Username changed. Sign in with it from now on.";
    /// "Security".
    AccountSecurityHeading = "Security";
    /// "1 recommended step".
    AccountSecurityStep = "1 recommended step";
    /// "{count} recommended steps".
    AccountSecuritySteps = "{count} recommended steps";
    /// "All set".
    AccountSecurityAllSet = "All set";
    /// "Checking…".
    AccountSecurityLoading = "Checking…";
    /// "Unknown".
    AccountSecurityUnknown = "Unknown";
    /// "Couldn't load this. Try again.".
    AccountSecurityLoadFailed = "Couldn't load this. Try again.";
    /// "Enter your password".
    AccountSecurityOwnPassword = "Enter your password";
    /// "Close".
    AccountSecurityClose = "Close";
    /// "Done".
    AccountSecurityDone = "Done";
    /// "Copied".
    AccountSecurityCopied = "Copied";
    /// The same under codes and a recovery kit, which show once.
    AccountSecretCopied = "Copied!";
    /// "That password is not right.".
    AccountSecurityWrongPassword = "That password is not right.";
    /// "Password is required.".
    AccountSecurityPasswordNeeded = "Password is required.";
    /// "Too many attempts. Wait a while, then try again.".
    AccountSecurityTooMany = "Too many failed attempts. Try again later.";
    /// A change got no answer.
    AccountUnconfirmed = "The server's reply could not be read, but your change may have been saved. Check before trying again.";
    /// The password change got no answer.
    AccountPasswordUnconfirmed =
        "The server did not confirm. Your password may have changed: if the old one stops \
             working, use the new one.";
    /// Turning two-factor on got no answer.
    AccountTwoFactorOnUnconfirmed =
        "The server did not confirm. Two-factor may be on now: keep your recovery codes and check the status here.";
    /// Turning two-factor off got no answer.
    AccountTwoFactorOffUnconfirmed =
        "The server did not confirm. Check the status here before you try again.";
    /// New recovery codes got no answer.
    AccountCodesUnconfirmed =
        "The server did not confirm. Your old codes may have stopped working: make new ones \
             again.";
    /// A new recovery kit got no answer.
    AccountKitUnconfirmed =
        "The server did not confirm. Your old recovery kit may have stopped working: make a \
             new one again.";
    /// "That did not work. Check your connection and try again.".
    AccountSecurityFailed = "Request failed.";
    /// This sign-in may not change it.
    AccountPasswordSignIn = "Sign in with your password to change this.";
    /// Two-factor was not turned on.
    AccountTwoFactorOnFailed = "Failed to enable 2FA.";
    /// The code was not taken.
    AccountTwoFactorConfirmFailed = "Failed to confirm 2FA";
    /// Two-factor was not turned off.
    AccountTwoFactorOffFailed = "Failed to disable 2FA.";
    /// No new recovery codes.
    AccountCodesFailed = "Could not create new recovery codes. Try again.";
    /// No new recovery kit.
    AccountKitFailed = "Could not create a recovery kit. Try again.";
    /// Whether there is a recovery kit did not come.
    AccountKitLoadFailed = "Could not load the recovery kit status.";
    /// The other devices were not signed out.
    AccountEndAllFailed = "Failed to sign out everywhere.";
    /// The account was not deleted.
    AccountDeleteFailed = "Failed to delete account.";
    /// Settings > Account text.
    AccountSecurityOthersStay =
        "Changed, but your other devices or API tokens are still signed in. Sign them out under Signed-in devices.";
    /// "Close without saving it?".
    AccountSecretTitle = "Unsaved changes";
    /// Settings > Account text.
    AccountSecretBody = "The recovery secret on screen is shown only once and cannot be shown again. Close without saving it?";
    /// "Close anyway".
    AccountSecretClose = "Discard";
    /// "Go back".
    AccountSecretStay = "Go back";
    /// Leaving while the server makes codes.
    AccountSecretWait = "Wait for the server to answer, or your new codes are lost.";
    /// Leaving a two-factor setup before it is on.
    AccountSetupTitle = "Stop turning on two-factor?";
    /// What that means for the authenticator app.
    AccountSetupBody =
        "Two-factor is not on yet. If you stop now, the code you added to your authenticator app will not work: remove it there, and start again for a new one.";
    /// "Two-factor authentication".
    AccountTwoFactorTitle = "Two-factor authentication";
    /// "Enabled".
    AccountTwoFactorOn = "Enabled";
    /// "Disabled: anyone with your password can sign in".
    AccountTwoFactorOff = "Disabled — anyone with your password can sign in";
    /// "Enable 2FA".
    AccountTwoFactorEnable = "Enable 2FA";
    /// "Manage".
    AccountTwoFactorManage = "Manage";
    /// "Add an extra layer of security to your account.".
    AccountTwoFactorAbout = "Add an extra layer of security to your account.";
    /// "Scan this QR code with your authenticator app:".
    AccountTwoFactorScan = "Scan this QR code with your authenticator app:";
    /// "Or enter this key by hand:".
    AccountTwoFactorEnterKey = "Or enter this key by hand:";
    /// "Copy key".
    AccountTwoFactorCopyKey = "Copy key";
    /// "Show setup link".
    AccountTwoFactorShowLink = "Show setup link";
    /// "Save these recovery codes now. You won't see them again:".
    AccountTwoFactorBackup = "Save these backup codes now — you won't see them again:";
    /// "Copy codes".
    AccountTwoFactorCopyCodes = "Copy codes";
    /// "6-digit code".
    AccountTwoFactorCode = "6-digit code";
    /// "Verify & activate".
    AccountTwoFactorVerify = "Verify & activate";
    /// "Please enter a valid 6-digit code.".
    AccountTwoFactorCodeInvalid = "Please enter a valid 6-digit code.";
    /// Settings > Account text.
    AccountTwoFactorCodeWrong =
        "That code is not right. Check the time on your phone and try the next code.";
    /// "This setup timed out. Cancel and start again.".
    AccountTwoFactorExpired = "This setup timed out. Cancel and start again.";
    /// Settings > Account text.
    AccountTwoFactorChanged =
        "Two-factor authentication was changed on another device. This page shows it now.";
    /// "Your account is protected with 2FA.".
    AccountTwoFactorProtected = "Your account is protected with 2FA.";
    /// "Disable 2FA".
    AccountTwoFactorDisable = "Disable 2FA";
    /// "2FA is required by this server and cannot be disabled.".
    AccountTwoFactorRequired = "2FA is required by this server and cannot be disabled";
    /// "Two-factor authentication enabled.".
    AccountTwoFactorNowOn = "Two-factor authentication enabled";
    /// "Two-factor authentication disabled.".
    AccountTwoFactorNowOff = "Two-factor authentication disabled";
    /// Settings > Account text.
    AccountCodesAbout = "Emergency recovery codes let you sign in without your authenticator app. Generating a new set invalidates the old one.";
    /// "Make new recovery codes".
    AccountCodesNew = "Regenerate recovery codes";
    /// "Recovery codes": the title over codes that still have to be saved.
    AccountCodesTitle = "Recovery codes";
    /// "Show": the hidden secret that still has to be saved.
    AccountSecretShow = "Show";
    /// "Save these recovery codes now. You won't see them again:".
    AccountCodesSave = "Save these recovery codes now — you won't see them again:";
    /// "Recovery kit".
    AccountKitTitle = "Recovery kit";
    /// "Set up".
    AccountKitReady = "Enrolled";
    /// "Used: you could be locked out if you lose your password".
    AccountKitUsed = "Used — you could be locked out if you lose your password";
    /// Settings > Account text.
    AccountKitMissing = "Not set up — you could be locked out if you lose your password";
    /// Settings > Account text.
    AccountKitAbout =
        "A recovery kit signs you back in if you lose your password and your two-factor device. Keep it offline: anyone with it and your username can take over this account. Creating a new kit replaces the old one, and a kit works once.";
    /// "Create recovery kit".
    AccountKitCreate = "Create recovery kit";
    /// "Replace recovery kit".
    AccountKitReplace = "Replace recovery kit";
    /// Settings > Account text.
    AccountKitSave = "Save this recovery kit secret now — you won't see it again. Store it somewhere safe and offline:";
    /// "Copy secret".
    AccountKitCopy = "Copy secret";
    /// "Password".
    AccountPasswordTitle = "Password";
    /// "Set".
    AccountPasswordSet = "Set";
    /// "Change…".
    AccountPasswordChange = "Change…";
    /// "Old password".
    AccountPasswordOld = "Old password";
    /// "New password".
    AccountPasswordNew = "New password";
    /// "Confirm new password".
    AccountPasswordConfirm = "Confirm new password";
    /// "Change password".
    AccountPasswordSubmit = "Change password";
    /// "Enter your current password.".
    AccountPasswordEnterOld = "Enter your current password.";
    /// "New password must be at least 8 characters.".
    AccountPasswordShort = "New password must be at least 8 characters.";
    /// "Passwords do not match.".
    AccountPasswordMismatch = "Passwords do not match.";
    /// Settings > Account text.
    AccountPasswordRefused = "Failed to change password.";
    /// "Password changed. Your other devices were signed out.".
    AccountPasswordChanged = "Password changed successfully.";
    /// Settings > Account text.
    AccountPasswordTokens =
        "Also revoke my API tokens. Bots and scripts that use them stop working.";
    /// "Signed-in devices".
    AccountSignedInTitle = "Signed-in devices";
    /// "1 device".
    AccountSignedInOne = "1 device";
    /// "{count} devices".
    AccountSignedInCount = "{count} devices";
    /// Settings > Account text.
    AccountSignedInAbout = "Every device signed in to your account. A device you sign out can no longer connect.";
    /// "Couldn't load your devices.".
    AccountSignedInFailed = "Could not load your devices.";
    /// "This device".
    AccountSignedInThis = "This device";
    /// "This device".
    AccountSignedInNew = "New";
    /// "This device".
    AccountSignedInNewOne = "1 new sign-in to review";
    /// "This device".
    AccountSignedInNewCount = "{count} new sign-ins to review";
    /// "{ip} · Last used {time}".
    AccountSignedInDetail = "{ip} · Last used {time}";
    /// "Unknown IP".
    AccountSignedInNoIp = "Unknown IP";
    /// "OwnCord desktop".
    AccountSignedInDesktop = "OwnCord desktop";
    /// "{browser} on {os}".
    AccountSignedInBrowser = "{browser} on {os}";
    /// "Unknown device".
    AccountSignedInUnknown = "Unknown device";
    /// "Sign out".
    AccountSignedInEnd = "Sign out";
    /// "Device signed out. Change your password if it must stay out.".
    AccountSignedInEnded = "Device signed out. It can no longer connect.";
    /// "Couldn't sign out the device. It is still signed in. Try again.".
    AccountSignedInEndFailed = "Failed to sign out the device.";
    /// "Sign out everywhere".
    AccountSignedInAll = "Sign out everywhere";
    /// Settings > Account text.
    AccountSignedInAllWarning =
        "This signs out every device, including this one. You will need to sign in again here.";
    /// "API tokens".
    AccountTokensTitle = "API tokens";
    /// Settings > Account text.
    AccountTokensAbout =
        "Tokens that let bots and scripts act as you. Revoke any you no longer use or do not recognise.";
    /// "Created {created} · Last used {used}".
    AccountTokensDetail = "Created {created} · Last used {used}";
    /// "never".
    AccountTokensNever = "never";
    /// "Revoke".
    AccountTokensRevoke = "Revoke";
    /// "API token revoked. It can no longer be used.".
    AccountTokensRevoked = "API token revoked. It can no longer be used.";
    /// "Couldn't revoke the API token. It still works. Try again.".
    AccountTokensRevokeFailed = "Failed to revoke the API token.";
    /// "Danger zone".
    AccountDeleteHeading = "Danger zone";
    /// "Permanently delete your account and all associated data.".
    AccountDeleteAbout = "Permanently delete your account and all associated data.";
    /// "Delete account".
    AccountDeleteTitle = "Delete account";
    /// Settings > Account text.
    AccountDeleteWarning = "Deletion is immediate and permanent: your account, messages and attachments are erased now and cannot be recovered. Server backups made before you delete keep a copy until they rotate out; if one is restored, your deletion is applied again. Images you shared may stay cached on other people's devices. Enter your password to confirm.";
    /// "Delete account".
    AccountDeleteConfirm = "Delete account";
    /// Settings > Account text.
    AccountDeleteLastAdmin =
        "You are the last admin of this server, so this account cannot be deleted.";
    /// "Account deleted.".
    AccountDeleteDone = "Account deleted successfully";
    /// "Unreviewed sign-in to your account".
    AccountSignInNoticeTitle = "Unreviewed sign-in to your account";
    /// "{detail}, and {count} more".
    AccountSignInNoticeMore = "{detail}, and {count} more";
    /// "Review devices".
    AccountSignInNoticeReview = "Review devices";
    /// Privacy & safety text.
    PrivacyDmHeading = "Direct messages";
    /// Privacy & safety text.
    PrivacyDmDesc =
        "Choose who can start a direct message with you. People you've already accepted or messaged first can still reach you.";
    /// Privacy & safety text.
    PrivacyDmLoading = "Loading your direct message settings…";
    /// Privacy & safety text.
    PrivacyDmLoadFailed = "Couldn't load your direct message settings.";
    /// Privacy & safety text.
    PrivacyRetry = "Retry";
    /// Privacy & safety text.
    PrivacySaveFailed = "Couldn't save that change. Your settings are unchanged.";
    /// Privacy & safety text.
    PrivacyRateLimited = "Too many changes in a minute. Try again shortly.";
    /// Privacy & safety text.
    PrivacyAllowDms = "Allow direct messages from server members";
    /// Privacy & safety text.
    PrivacyAllowDmsDesc =
        "When this is off, members you haven't accepted or messaged first can't start a direct message with you.";
    /// Privacy & safety text.
    PrivacyRequests = "Message requests";
    /// Privacy & safety text.
    PrivacyRequestsDesc =
        "When this is off, a first message from someone you haven't accepted goes straight to your direct messages instead of Requests. A request you already ignored stays ignored.";
    /// Privacy & safety text.
    PrivacyRequestsDisabled = "Turn on direct messages from server members to change this.";
    /// Privacy & safety text.
    PrivacyBlockedHeading = "Blocked users";
    /// Privacy & safety text.
    PrivacyBlockedDesc =
        "People you've blocked can't message you and their messages are hidden. Unblock someone to hear from them again.";
    /// Privacy & safety text.
    PrivacyBlockedLoading = "Loading blocked users…";
    /// Privacy & safety text.
    PrivacyBlockedLoadFailed = "Couldn't load your blocked users.";
    /// Privacy & safety text.
    PrivacyBlockedEmpty = "You haven't blocked anyone.";
    /// Privacy & safety text.
    PrivacyUnblock = "Unblock";
    /// Privacy & safety text.
    PrivacyUnknownUser = "Unknown user";
    /// The last recovery code was used.
    RecoveryCodesNone =
        "That was your last recovery code for {server}. Make new ones in Settings > Account.";
    /// "Recovery codes left: {count}..."
    RecoveryCodesLeft =
        "Recovery codes left for {server}: {count}. Make new ones in Settings > Account.";
}
