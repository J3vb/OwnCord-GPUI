//! Call encryption: security state, shields and trusted keys.

keys! {
    /// The row of how the call is secured.
    RoomInfoSecurity = "Security";
    /// The call has no end-to-end encryption.
    RoomInfoUnsecured = "Unsecured";
    /// People whose key is not trusted: `{count}`.
    RoomInfoBlocked = "Blocked ({count})";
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
    ShieldBlocked = "Blocked: this key is new and not trusted yet. Click to review";
    /// No key, or one that does not check out.
    ShieldUnverified = "Blocked: this participant's key is missing or its signature is invalid";
    /// The saved keys are not readable.
    ShieldUnknown =
        "Could not check this participant's identity: the saved keys can't be read or added to, so they are blocked until that works again";
    /// The dialog with a person's keys (UI-67): `{name}`.
    TrustedKeysTitle = "Keys you trust for {name}";
    /// Its explanation: `{name}`.
    TrustedKeysHelp =
        "Compare the number with what {name} sees for themselves, in person or by phone.";
    /// The key used in the call.
    TrustedKeysInCall = "In this call";
    /// The key used in the call, not confirmed.
    TrustedKeysInCallChanged = "In this call · changed, not confirmed";
    /// A key not used in the call.
    TrustedKeysOlder = "Older key";
    /// Confirms a key.
    TrustedKeysConfirm = "Confirm";
    /// Forgets a key.
    TrustedKeysForget = "Forget";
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
        "Your change to the keys works now, but it couldn't be saved. After a restart you are asked again.";
    /// Closes the dialog.
    TrustedKeysDone = "Done";
    /// The warning about a blocked person.
    IdentityTitle = "Identity not verified";
    /// What it means.
    IdentityHelp =
        "This participant is blocked from the encrypted call: they use a key you haven't seen before, and there is no room for another. This can be a new device, but it can also mean that someone changed their key. Compare the number with them, in person or by phone, before you trust it.";
    /// What trusting does.
    IdentityNote =
        "Trusting adds this key and forgets an old one, an unconfirmed one first. You can forget other keys from their shield.";
    /// The person's row.
    IdentityPerson = "Participant";
    /// The new key's row.
    IdentityNewKey = "New key";
    /// Trusts the key.
    IdentityTrust = "Trust this key";
    /// Trusting failed.
    IdentityTrustFailed =
        "Couldn't save the new security key, so the participant stays blocked. Try again.";
    /// Somebody uses a new key: `{name}`.
    VoicePeerKeyChanged =
        "{name} is using a key you haven't seen before. The call continues. If you didn't expect this, compare safety numbers with them.";
}
