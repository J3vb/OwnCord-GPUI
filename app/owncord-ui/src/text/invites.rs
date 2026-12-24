//! Inviting people to a server (UI-108). The texts are those of
//! J3vb/OwnCord (AGPL-3.0): `Client/src/i18n/shell.ts`.

keys! {
    /// The button under the server's name, and the window's title.
    InviteTitle = "Invite people";
    /// The same in the menus of the server and of a channel.
    InviteMenu = "Invite people";
    /// Above the link: `{server}`.
    InviteLead = "Anyone with this link can join {server}.";
    /// While the links are read.
    InviteLoading = "Loading\u{2026}";
    /// They could not be read.
    InviteLoadFailed = "Couldn't load the invites.";
    /// The button after that.
    InviteRetry = "Retry";
    /// There are none.
    InviteEmpty = "No active invites";
    /// The button beside the link.
    InviteCopyLink = "Copy link";
    /// The button on a row.
    InviteCopy = "Copy";
    /// The link is on the clipboard.
    InviteCopied = "Invite link copied";
    /// A part of the window.
    InviteNewLink = "New link";
    /// A choice for a new link.
    InviteExpiresAfter = "Expires after";
    /// A choice for a new link.
    InviteMaxUses = "Max uses";
    /// Expires after.
    InviteNever = "Never";
    /// Max uses.
    InviteNoLimit = "No limit";
    /// One hour.
    InviteHour = "1 hour";
    /// `{count}`.
    InviteHours = "{count} hours";
    /// One day.
    InviteDay = "1 day";
    /// `{count}`.
    InviteDays = "{count} days";
    /// The button that makes one.
    InviteCreate = "Create link";
    /// The server did not make it.
    InviteCreateFailed = "Couldn't create the link. Try again.";
    /// The list under the link on top: `{count}`.
    InviteOtherLinks = "Other links \u{b7} {count}";
    /// The list without a link on top: `{count}`.
    InviteActiveLinks = "Active links \u{b7} {count}";
    /// About a link: `{name}`.
    InviteMadeBy = "Made by {name}";
    /// About a link.
    InviteNotUsed = "Not used yet";
    /// About a link.
    InviteUse = "1 use";
    /// About a link: `{count}`.
    InviteUses = "{count} uses";
    /// About a link: `{count}`, `{max}`.
    InviteUsesOfMax = "{count} of {max} uses";
    /// About a link.
    InviteNeverExpires = "Never expires";
    /// About a link: `{when}`.
    InviteExpiresIn = "Expires in {when}";
    /// The mark of a link whose time is over.
    InviteExpired = "Expired";
    /// The mark of a link that was used as often as it can be.
    InviteUsedUp = "Used up";
    /// The button that ends a link.
    InviteRevoke = "Revoke";
    /// The same after one click.
    InviteRevokeSure = "Sure?";
    /// The server did not end it.
    InviteRevokeFailed = "Couldn't revoke the link. It still works. Try again.";
}
