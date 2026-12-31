//! Newer versions of the app, the About page and "What's new" after an
//! update. Ported from J3vb/OwnCord `Client/src/i18n/whatsNew.ts`,
//! `connect.ts`, `settingsAdvancedEntries.ts` and `feedbackNotice.ts`
//! (AGPL-3.0).

keys! {
    /// The button in the top bar.
    UpdateButton = "Update";
    /// The card: the app can install {version}.
    UpdateReady = "OwnCord {version} is ready to install";
    /// The card where the app cannot install it by itself.
    UpdateAvailable = "Update v{version} available";
    /// Opens the notes of the new version.
    UpdateSeeNew = "See what's new";
    /// Closes the card.
    UpdateLater = "Later";
    /// Installs the new version (the title bar).
    UpdateNow = "Update Now";
    /// The same in Settings.
    AboutUpdateNow = "Update now";
    /// Installs it although a server does not work with it yet.
    UpdateAnyway = "Update anyway";
    /// The card and About: the saved server the new version does not work with.
    UpdateLeaves = "{servers} does not work with it yet. You can't connect there until its owner updates that server.";
    /// The same for more than one server.
    UpdateLeavesMany = "These servers do not work with it yet: {servers}. You can't connect there until their owners update them.";
    /// Opens the page to download from.
    UpdateDownload = "Download";
    /// Megabytes so far.
    UpdateProgress = "{received} of {total} MB";
    /// While it downloads.
    UpdateDownloading = "Downloading update…";
    /// The same, with how far it is.
    UpdateDownloadingPercent = "Downloading update… {percent}%";
    /// It is in place.
    UpdateRestarting = "Update installed. Restarting…";
    /// Downloaded, but the app had to ask something before it quits.
    UpdateWaiting = "OwnCord {version} is ready to install";
    /// It did not work; a reason follows.
    UpdateFailed = "Update failed. Please try again later.";
    /// Tries again.
    UpdateRetry = "Retry";
    /// Closes the card after a failure.
    UpdateDismiss = "Dismiss";
    /// Why: no connection.
    UpdateFailedNetwork = "The download stopped. Check your connection and try again.";
    /// Why: not what was announced, or not signed.
    UpdateFailedDamaged = "The download did not pass its checks, so nothing was installed.";
    /// Why: the disk.
    UpdateFailedDisk = "Couldn't save it. Is the disk full, or the app's folder read-only?";
    /// Why: the new files.
    UpdateFailedInstall = "Couldn't put it in place. Your version still works.";
    /// Why: the offer is old.
    UpdateFailedOld = "This offer is too old. Check for updates again.";
    /// About: the offer, as a card.
    AboutUpdateTitle = "Version {version} is available";
    /// About: under it.
    AboutUpdateDesc = "You have {current}. The app restarts to finish the update.";
    /// About: under it, where the app cannot install it.
    AboutUpdateByHand = "You have {current}. Update it the way you installed it.";
    /// About: over the notes of the offer.
    AboutUpdateNotesFor = "What's coming in {version}";
    /// About: in place of them, when the offer has none.
    AboutUpdateNotesMissing = "See the release notes on GitHub.";
    /// About: nothing was heard for weeks.
    AboutUpdateOverdue =
        "OwnCord couldn't check for updates for a long time. See the releases on GitHub.";
    /// The switch for asking by itself.
    UpdateChecks = "Look for new versions";
    /// Under it.
    UpdateChecksDesc = "Asks GitHub now and then. It sends nothing about you or your servers.";
    /// The row to ask now.
    UpdatesHeading = "Updates";
    /// The button.
    UpdatesCheck = "Check for updates";
    /// While it runs.
    UpdatesChecking = "Checking for updates…";
    /// Nothing newer.
    UpdatesUpToDate = "You're up to date.";
    /// It is not known.
    UpdatesFailed = "Couldn't check for updates. Try again later.";
    /// A copy that never asks.
    UpdatesNone = "This build does not update itself.";
    /// The first start: what the app will do by itself.
    UpdateChecksTitle = "Checking for updates";
    /// Under it.
    UpdateChecksFirst = "OwnCord asks GitHub now and then if there is a new version. It sends nothing about you or your servers.";
    /// Turns that off.
    UpdateChecksOff = "Don't check";
    /// Leaves it on.
    UpdateChecksOk = "OK";
    /// About: the app and its version.
    AboutAppName = "OwnCord v{version}";
    /// About section.
    AboutAppSection = "Application";
    /// About: the kind of app.
    AboutDesktop = "Desktop app";
    /// Link to the source.
    AboutGithub = "OwnCord on GitHub";
    /// Section with this version's notes.
    AboutNotesFor = "What's new in {version}";
    /// No notes in this build.
    AboutNotesMissing = "This build has no release notes. See the releases on GitHub.";
    /// Section with the versions before.
    AboutHistory = "Version history";
    /// No versions before.
    AboutHistoryEmpty = "No earlier versions are listed.";
    /// Link to all of them.
    AboutFullHistory = "Full release history on GitHub";
    /// One of them.
    AboutVersion = "Version {version}";
    /// Section.
    AboutLicenceSection = "Licence and source code";
    /// The licence in short.
    AboutLicenceText = "OwnCord is free software under the GNU Affero General Public License, version 3. You can read, change and share its source code.";
    /// Link to it.
    AboutLicenceLink = "Licence (AGPL-3.0)";
    /// Link to the source.
    AboutSourceLink = "Source code of this version";
    /// What the notices are.
    AboutNoticesDesc = "OwnCord is built with open-source software. Their licences ask that these notices travel with the app.";
    /// Opens them.
    AboutNotices = "Third-party notices";
    /// None in this build.
    AboutNoticesEmpty = "This build carries no notice list. The released apps do.";
    /// What's new: over the title.
    WhatsNewUpdatedTo = "Updated to {version}";
    /// What's new: the title.
    WhatsNewTitle = "What's new in OwnCord";
    /// What's new: closes it.
    WhatsNewClose = "Got it";
    /// The card after an update.
    FeedbackTitle = "Help shape what's next";
    /// What it asks.
    FeedbackBody = "What's bugging you? What's missing? What do you love? And how did setup go?";
    /// Link.
    FeedbackReddit = "Reddit";
    /// Link.
    FeedbackGithub = "GitHub";
}
