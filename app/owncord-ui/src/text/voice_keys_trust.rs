//! Call encryption: security state, shields and trusted keys.

keys! {
    /// The row of how the call is secured.
    RoomInfoSecurity = "Security";
    /// The call has no end-to-end encryption.
    RoomInfoUnsecured = "Unsecured";
    /// People whose key is not trusted: `{count}`.
    RoomInfoBlocked = "Blocked ({count})";
    /// People whose sound does not decrypt (also the chip of the call,
    /// UI-193): `{count}`.
    VoiceNotDecrypted = "Not decrypted ({count})";
    /// What that means.
    VoiceNotDecryptedTooltip =
        "Not everybody's sound can be decrypted. OwnCord keeps asking for the call's key.";
    /// The mark on one of them.
    PersonNotDecrypted =
        "Can't decrypt their sound. OwnCord keeps asking for the call's key.";
    /// People with a new key: `{count}`.
    RoomInfoNewKey = "New key ({count})";
    /// The user's own shield (UI-67): `{number}`.
    ShieldOwn = "Your safety number: {number} · Compare it with the number they see for you";
    /// The same key as before: `{number}`.
    ShieldVerified =
        "Same key as before · Safety number: {number} · Compare it with them to confirm it is them";
    /// The first key of somebody: `{number}`.
    ShieldFirstSight =
        "First key seen for them, now saved · Safety number: {number} · Compare it with them to confirm it is them";
    /// A key not seen before: `{number}`.
    ShieldChanged =
        "Key changed, not yet confirmed · Safety number: {number} · Compare it with them to confirm it is them";
    /// A key that waits for the user's trust.
    ShieldBlocked = "Blocked: this key is new and not trusted yet. Click to review.";
    /// No key, or one that does not check out.
    ShieldUnverified = "Blocked — unverified: this participant's key is missing or its signature is invalid. Click to review";
    /// The saved keys are not readable.
    ShieldUnknown = "Could not check this participant's identity — key storage is unavailable, so they are blocked for E2EE until it recovers";
    /// The dialog with a person's keys (UI-67): `{name}`.
    TrustedKeysTitle = "Keys you trust for {name}";
    /// Its explanation: `{name}`.
    TrustedKeysHelp = "One key per device. Compare the safety number with {name}, in person or over another app, to confirm it is them.";
    /// The key used in the call.
    TrustedKeysInCall = "In this call";
    /// The key used in the call, not confirmed.
    TrustedKeysInCallChanged = "In this call \u{b7} key changed, not yet confirmed";
    /// A key not used in the call.
    TrustedKeysOlder = "Older key";
    /// Confirms a key.
    TrustedKeysConfirm = "Confirm this key";
    /// Forgets a key.
    TrustedKeysForget = "Forget this key";
    /// No keys: `{name}`.
    TrustedKeysNone = "No saved keys for {name} yet.";
    /// The keys could not be read.
    TrustedKeysUnreadable = "Couldn't read the saved keys. Try again.";
    /// Confirming failed.
    TrustedKeysConfirmFailed = "Couldn't confirm that key. Try again.";
    /// Forgetting failed.
    TrustedKeysForgetFailed = "Couldn't forget that key. Try again.";
    /// A change to the keys is not on disk.
    TrustedKeysNotSaved =
        "Couldn't save your change to the keys. It works now, but you are asked again after a restart.";
    /// Closes the dialog.
    TrustedKeysDone = "Done";
    /// Under the list.
    TrustedKeysFootnote = "A device that comes back with a forgotten key shows as \u{201c}Key changed, not yet confirmed\u{201d} again. The key in this call can't be forgotten.";
    /// The warning about a blocked person.
    IdentityTitle = "Identity Not Verified";
    /// What it means.
    IdentityHelp =
        "This person is blocked from the encrypted call: they use a key you haven't seen before, and there is no room for another. This can be a new device, but it can also mean that someone changed their key. Compare the number with them, in person or by phone, before you trust it.";
    /// What trusting does.
    IdentityNote =
        "Trusting adds this key and forgets an old one, an unconfirmed one first. You can forget other keys from their shield.";
    /// The person's row.
    IdentityPerson = "Participant";
    /// The new key's row.
    IdentityNewKey = "New key";
    /// Trusts the key.
    IdentityTrust = "Trust this key as well";
    /// Trusting failed.
    IdentityTrustFailed = "Couldn't save the new security key — the participant stays blocked. Try again.";
    /// Somebody in the call has a key that is not trusted: `{name}`.
    VoicePeerBlocked =
        "{name} uses a new key you haven't trusted yet. They may still hear you in this call, so review the key before you say anything private.";
    /// Opens the warning about that key.
    VoiceReviewKey = "Review key";
    /// The join ended because of the key of whoever holds the call's:
    /// `{name}`.
    VoiceHolderBlocked =
        "Couldn't join the call, because you haven't trusted {name}'s new key yet. Review the key, then join again.";
    /// The same, with no key to trust: `{name}`.
    VoiceHolderUnverified =
        "Couldn't join the call, because {name}'s key is missing or damaged. Ask them to join again.";
    /// The same, when the saved keys are not readable: `{name}`.
    VoiceHolderUnknown =
        "Couldn't join the call, because the saved keys can't be read or added to, so {name} couldn't be checked.";
    /// Somebody uses a new key: `{name}`.
    VoicePeerKeyChanged =
        "{name} is using a key you haven't seen before. The call continues. If you didn't expect this, compare safety numbers with them.";
}
