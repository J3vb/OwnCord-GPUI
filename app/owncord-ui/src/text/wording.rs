//! Checks every text against the rules for words (D-548).

use super::{
    Key, age, calls, channels, composer, connect, device_sign_in, diagnostics, dms, forums,
    forward, games, invites, keybinds, manage, media, members, messages, moderation, music, people,
    polls, profile, report, search, servers, settings, share, shell, songs, sounds, standing,
    streamer, themes, updates, video, voice, voice_keys_trust, voice_messages, watching,
};

/// Every text, by area. An area that is missing here is unused code to
/// clippy, so it does not go unnoticed.
const AREAS: &[&[Key]] = &[
    age::ALL,
    calls::ALL,
    channels::ALL,
    composer::ALL,
    connect::ALL,
    device_sign_in::ALL,
    diagnostics::ALL,
    dms::ALL,
    forums::ALL,
    forward::ALL,
    games::ALL,
    invites::ALL,
    keybinds::ALL,
    manage::ALL,
    media::ALL,
    members::ALL,
    messages::ALL,
    moderation::ALL,
    report::ALL,
    music::ALL,
    people::ALL,
    polls::ALL,
    profile::ALL,
    search::ALL,
    servers::ALL,
    settings::ALL,
    share::ALL,
    shell::ALL,
    songs::ALL,
    sounds::ALL,
    standing::ALL,
    streamer::ALL,
    themes::ALL,
    updates::ALL,
    video::ALL,
    voice::ALL,
    voice_keys_trust::ALL,
    voice_messages::ALL,
    watching::ALL,
];

/// Words that keep their capital anywhere: products, short forms and keys.
/// A word in capitals only (GIF, ID, 2FA) needs no place here.
const NAMES: &[&str] = &[
    "OwnCord",
    "Discord",
    "GitHub",
    "Klipy",
    "Mbps",
    "YouTube",
    "Studio",
    "Streamlabs",
    "XSplit",
    "PCs",
    "WebSocket",
    "WebP",
    "GIFs",
    "DMs",
    "Ctrl",
    "Shift",
    "Enter",
    "Esc",
    "Tab",
    "Up",
    "Down",
    "Backspace",
];

/// Names of several words.
const LONG_NAMES: &[&str] = &[
    "GNU Affero General Public License",
    "GNOME Settings > Keyboard > Shortcuts",
    "KDE System Settings > Shortcuts",
    "(Ubuntu/Debian)",
    "(Fedora)",
    "(Arch)",
];

/// Sentences that name something on screen (a page of the settings, a
/// button, a switch) and what they name. The name is written as it stands
/// there, so a new name there has to come here too.
const SAYS: &[(Key, &[Key])] = &[
    (Key::AddPhoneNotYours, &[Key::AddPhoneRefuse]),
    (Key::QrSignInSteps, &[Key::Settings, Key::TabAccount]),
    (Key::AccountSecurityOthersStay, &[Key::AccountSignedInTitle]),
    (Key::CallStageHint, &[Key::CallStage]),
    (
        Key::CertMismatchDescription,
        &[Key::CertCurrent, Key::CertReject],
    ),
    (Key::DeleteShiftTip, &[Key::ActionDelete]),
    (
        Key::DiagMicrophoneFailed,
        &[Key::Settings, Key::TabVoiceVideo],
    ),
    (
        Key::DiagMicrophoneSilent,
        &[Key::Settings, Key::TabVoiceVideo],
    ),
    (Key::EventLogDesc, &[Key::HelpCopy]),
    (Key::ForumEmptyHint, &[Key::ForumNewPost]),
    (Key::GraphicsCardFailed, &[Key::GraphicsCardAuto]),
    (Key::GraphicsCardMissing, &[Key::GraphicsCardAuto]),
    (Key::HelpFolderFailed, &[Key::HelpSave]),
    (
        Key::KeybindsTalkModeOff,
        &[Key::TabVoiceVideo, Key::MicInputMode],
    ),
    (Key::LogOutForgets, &[Key::AutoConnect]),
    (Key::MicModeNoKey, &[Key::Settings, Key::TabKeybinds]),
    (Key::MicModeUnseen, &[Key::Settings, Key::TabKeybinds]),
    (Key::ModNicknameBody, &[Key::ModNicknameReset]),
    (Key::PrivacyRequestsDesc, &[Key::DmRequestsTab]),
    (Key::RecoveryCodesLeft, &[Key::Settings, Key::TabAccount]),
    (Key::RecoveryCodesNone, &[Key::Settings, Key::TabAccount]),
    (Key::ReportSent, &[Key::Settings, Key::TabPrivacySafety]),
    (Key::ReportTwice, &[Key::Settings, Key::TabPrivacySafety]),
    (
        Key::ReportUnconfirmed,
        &[Key::StandReports, Key::Settings, Key::TabPrivacySafety],
    ),
    (Key::ServersAutoLoginOff, &[Key::ServersAutoLogin]),
    (Key::ServersAutoLoginOn, &[Key::ServersAutoLogin]),
    (Key::ShareDefaults, &[Key::Settings]),
    (
        Key::ShareSetQualityDesc,
        &[Key::ShareMedium, Key::ShareHigh, Key::ShareSource],
    ),
    (Key::StickerNoneHint, &[Key::PickerStickers]),
    (Key::TalkNotWorking, &[Key::Settings, Key::TabKeybinds]),
    (Key::ThemePictureDesc, &[Key::ThemeCopy]),
    (Key::YourGamesDesc, &[Key::GameShow]),
    (Key::YourPlayersDesc, &[Key::GameShow]),
    (Key::VoiceInputFailed, &[Key::Settings, Key::TabVoiceVideo]),
    (Key::VoiceOutputFailed, &[Key::Settings, Key::TabVoiceVideo]),
];

/// Texts that are, letter by letter, those of the current client, which has
/// other habits than these rules (D-597).
const AS_THERE: &[Key] = &[
    Key::ForumFailed,
    Key::ForumNewPost,
    Key::ModRetry,
    Key::ModEnforceHint,
    Key::ChannelSlowLater,
    Key::CopyUserId,
    Key::DmShowMembers,
    Key::DmShowProfile,
    Key::EditProfile,
    Key::QrSignInNumberHint,
    Key::CertFirstUseDescription,
    Key::CertFirstUseAccept,
    Key::CertMismatchHeading,
    Key::CertMismatchDescription,
    Key::CertFirstUseTitle,
    Key::CertMismatchTitle,
    Key::CertMismatchAccept,
    Key::BrandTagline,
    Key::ServersAddRow,
    Key::DeckChecking,
    Key::ProfileBannerColour,
    Key::AppearanceAccent,
    Key::AppearanceAccentDesc,
    Key::AppearanceDensityDesc,
    Key::GameLooking,
    Key::GameNoPrograms,
    Key::GamePickDesc,
    Key::AccessTextSizeDesc,
    Key::SettingsSuppressEveryoneDesc,
    Key::ImagesLinkPreviewDesc,
    Key::ImagesResetDesc,
    Key::ThemeSystem,
    Key::LaunchAtLoginDesc,
    Key::StreamerOnObsDesc,
    Key::ImagesAnimateDesc,
    Key::ImagesAnimateEmojiDesc,
    Key::ImagesSendGifsDesc,
    Key::ImagesEmojiButtonDesc,
    Key::ImagesStickerButtonDesc,
    Key::ImagesGifButtonDesc,
    Key::AccessSaturationDesc,
    Key::ImagesStickerButton,
    Key::ImagesPollButton,
    Key::ImagesPollButtonDesc,
    Key::DeveloperModeDesc,
    Key::LaunchAtLoginFailed,
    Key::AccessColours,
    Key::AccessRoleColours,
    Key::AccessRoleColoursDesc,
    Key::StartMinimized,
    Key::EmojiSearch,
    Key::PinsTitle,
    Key::CallCardAcceptWord,
    Key::CallCardDeclineWord,
    Key::CallCardDirect,
    Key::CallTileYou,
    Key::CallTileScreen,
    Key::CallCardGroup,
    Key::CallNoAnswerNow,
    Key::CallViewPeople,
    Key::CallViewStrip,
    Key::HeaderSearch,
    Key::SearchLoadingMore,
    Key::SearchMessagesPlaceholder,
    Key::SearchSearching,
    Key::MemberForceLogout,
    Key::KeybindsGlobalHint,
    Key::KeybindsGlobalUnsupported,
    Key::KeybindsNeedsModifier,
    Key::KeybindsPortalFailed,
    Key::KeybindsPortalUnnamed,
    Key::KeybindsPortalWaiting,
    Key::KeybindsPressFunctionKey,
    Key::KeybindsPressKey,
    Key::KeybindsTalkHint,
    Key::KeybindsTalkPortalHint,
    Key::KeybindsTalkUnsupported,
    Key::KeybindsUsedByTalk,
    Key::MenuCopyChannelId,
    Key::MenuAddReaction,
    Key::MenuCopyId,
    Key::MenuCopyMessageLink,
    Key::MenuCopyText,
    Key::MenuCreateThread,
    Key::MenuDelete,
    Key::MenuEdit,
    Key::MenuMarkUnread,
    Key::MenuPin,
    Key::MenuReportMessage,
    Key::MenuUnpin,
    Key::PersonCopyId,
    Key::MemberListToggle,
    Key::MemberRemoveTimeout,
    Key::MemberTimeout10m,
    Key::MemberTimeout1d,
    Key::MemberTimeout1h,
    Key::MemberTimeout1w,
    Key::MemberTimeout5m,
    Key::MemberTimeout60s,
    Key::MenuAddReaction,
    Key::MenuCopyChannelId,
    Key::MenuCopyId,
    Key::MenuCopyMessageLink,
    Key::MenuCopyText,
    Key::MenuCreateThread,
    Key::MenuDelete,
    Key::MenuEdit,
    Key::MenuMarkUnread,
    Key::MenuPin,
    Key::MenuReportMessage,
    Key::MenuUnpin,
    Key::ModNicknameItem,
    Key::PersonCopyId,
    Key::PersonMemberSince,
    Key::PictureCopy,
    Key::PictureCopyLink,
    Key::PictureOpenLink,
    Key::PictureSave,
    Key::MicBufferDesc,
    Key::MicSoftSpeechDesc,
    Key::MicGrant,
    Key::MicRequesting,
    Key::MicStillBlocked,
    Key::VoiceRoomNearLimit,
    Key::VoiceRoomNoLimit,
    Key::VoiceRoomUnnamed,
    Key::MicTestFailed,
    Key::RoomAfkHint,
    Key::RoomCreateHint,
    Key::RoomTempHint,
    Key::ServerModeration,
    Key::ShareCrisp,
    Key::ShareGameDesc,
    Key::ShareMusicDesc,
    Key::ShareSetWindowsPicker,
    Key::ShareSetWindowsPickerDesc,
    Key::ShareSmooth,
    Key::StatusDnd,
    Key::VideoFormatUnknown,
    Key::VoiceConnected,
    Key::VoicePanelNoise,
    Key::YourGamesDesc,
    Key::YourPlayersDesc,
];

/// Short marks, date patterns and formats that are capitals only.
const CAPITALS: &[Key] = &[
    Key::ComposerGif,
    Key::RoomAfk,
    Key::GifMark,
    Key::ReplyPingOn,
    Key::ReplyPingOff,
    Key::ChannelPreviewNew,
    Key::NewLine,
    Key::TagWebhook,
    Key::TagImported,
    Key::NoticeWebhookTagged,
    Key::Live,
    Key::CallCam,
    Key::UpdateChecksOk,
    Key::VideoFormatVp8,
    Key::VideoFormatVp9,
    Key::AppearanceDateMdy,
    Key::AppearanceDateDmy,
    Key::AppearanceDateYmd,
];

/// Titles of windows and headings with a count: the dash there is a sign
/// between two names, not punctuation.
const DASHES: &[Key] = &[
    Key::CallWindowTitle,
    Key::TrayTooltipUnreadOne,
    Key::TrayTooltipUnread,
    Key::MembersInGame,
    Key::MembersOnline,
    Key::MembersAway,
    Key::MembersDnd,
    Key::MembersOffline,
];

/// American spellings of words we use.
const AMERICAN: &[&str] = &[
    "color", "favorite", "center", "license", "gray", "minimiz", "recogniz", "organiz", "customiz",
    "behavior", "canceled", "anymore",
];

/// The texts that break a rule, each with its key.
fn breaking(rule: impl Fn(Key, &str) -> bool) -> Vec<String> {
    (AREAS.iter().flat_map(|area| area.iter()))
        .filter(|key| !AS_THERE.contains(key) && rule(**key, key.english))
        .map(|key| format!("{key:?}: {}", key.english))
        .collect()
}

/// `text` without its values and the names it may use.
fn plain(key: Key, text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        out.push('x');
        rest = after.split_once('}').map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    let said = SAYS.iter().filter(|(k, _)| *k == key);
    let names = said.flat_map(|(_, names)| names.iter().map(|k| k.english));
    names
        .chain(LONG_NAMES.iter().copied())
        .fold(out, |text, name| text.replace(name, "x"))
}

/// Whether a word after the first of a sentence starts with a capital.
fn capital_inside(text: &str) -> bool {
    let mut first = true;
    for piece in text.split_whitespace() {
        for word in piece.split(|c: char| !c.is_alphanumeric()) {
            let capital = word.starts_with(char::is_uppercase)
                && word.contains(char::is_lowercase)
                && !NAMES.contains(&word);
            if capital && !first {
                return true;
            }
            first &= word.is_empty();
        }
        if piece.ends_with(['.', '?', '!', '\u{b7}', '\u{203a}']) {
            first = true;
        }
    }
    false
}

#[test]
fn only_the_first_word_has_a_capital() {
    let wrong = breaking(|key, text| capital_inside(&plain(key, text)));
    assert_eq!(wrong, Vec::<String>::new());

    for (key, names) in SAYS {
        for name in *names {
            assert!(
                key.english.contains(name.english),
                "{key:?} does not say {:?}",
                name.english
            );
        }
    }
    for wrong in ["Copy Link", "Do Not Disturb", "Saved. Try It again"] {
        assert!(capital_inside(wrong), "{wrong}");
    }
    for right in [
        "Copy message ID",
        "Open GIFs",
        "Saved. Try it again",
        "Mark",
    ] {
        assert!(!capital_inside(right), "{right}");
    }
}

#[test]
fn headings_are_not_typed_in_capitals() {
    let wrong = breaking(|key, text| {
        let text = plain(key, text).replace('x', "");
        let letters = text.chars().filter(|c| c.is_alphabetic());
        letters.clone().count() > 1
            && letters.clone().all(char::is_uppercase)
            && !CAPITALS.contains(&key)
    });
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn three_dots_are_one_sign() {
    assert_eq!(breaking(|_, t| t.contains("..")), Vec::<String>::new());
}

/// Two sentences end with a dot, and so does what could not be done. A label
/// has none.
#[test]
fn sentences_end_with_a_dot() {
    let wrong = breaking(|key, text| {
        let text = plain(key, text);
        let two = text.match_indices(". ").any(|(at, dot)| {
            let next = text.get(at + dot.len()..).unwrap_or("");
            next.starts_with(|c: char| c.is_uppercase() || c == 'x')
        });
        let failed = ["Couldn't ", "Can't ", "You can't "]
            .iter()
            .any(|start| text.starts_with(start));
        // A value at the end brings its own dot.
        (two || failed) && !text.ends_with(['.', '?', '!', '\u{2026}', ':', 'x'])
    });
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_new_thought_is_a_new_sentence() {
    let wrong = breaking(|key, text| {
        text.contains(';')
            || !DASHES.contains(&key)
                && [" \u{2014} ", " \u{2013} "]
                    .iter()
                    .any(|d| text.contains(d))
    });
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn the_spelling_is_british_and_a_percent_sign_stands_at_its_number() {
    let wrong = breaking(|key, text| {
        let text = plain(key, text).to_lowercase();
        AMERICAN.iter().any(|word| text.contains(word)) || text.contains(" %")
    });
    assert_eq!(wrong, Vec::<String>::new());
}

/// Words that were dropped for the one that D-548 names, so that a thing does
/// not get a second name again.
#[test]
fn one_thing_has_one_name() {
    let dropped = [
        "backup code",
        "keychain",
        "keyring",
        "computer",
        "unknown member",
        "unknown account",
        "in settings, ",
        "server settings",
        "participant",
    ];
    let wrong = breaking(|_, text| {
        let text = text.to_lowercase();
        // A label that only says this is the Retry button.
        text == "try again" || dropped.iter().any(|name| text.contains(name))
    });
    assert_eq!(wrong, Vec::<String>::new());
}

/// What did not work is said in one way: "Couldn't pin the message."
#[test]
fn what_did_not_work_begins_with_couldnt() {
    let others = ["failed to ", "could not", "unable to"];
    let wrong = breaking(|_, text| {
        let text = text.to_lowercase();
        others.iter().any(|words| text.contains(words))
    });
    assert_eq!(wrong, Vec::<String>::new());
}
