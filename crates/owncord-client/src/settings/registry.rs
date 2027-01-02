//! The settings registry (section 10.6): every setting is declared once here,
//! with its key, kind, default, group and search words. The store validates
//! against it. The settings screens name each row's label beside the key
//! (`feat-settings::pages::Setting`), and a test there fails when a key has
//! no row.
//!
//! Keys are stable: they are the names in `settings.json` and what the
//! one-time import from the current client maps onto. Never reuse a key for
//! a different meaning; add a new key (and a migration if old values move).

mod keys;
mod shared;
mod unlisted;

use std::sync::Arc;

/// A setting's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingValue {
    /// On or off.
    Bool(bool),
    /// A whole number.
    Int(i64),
    /// A choice or a device id.
    Text(Arc<str>),
}

impl SettingValue {
    /// The value as JSON for `settings.json`.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Bool(b) => serde_json::Value::Bool(*b),
            Self::Int(i) => serde_json::Value::from(*i),
            Self::Text(t) => serde_json::Value::String(t.to_string()),
        }
    }

    /// The bool, if this is one.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// The number, if this is one.
    #[must_use]
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(i) => Some(*i),
            _ => None,
        }
    }

    /// The text, if this is one.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(t) => Some(t),
            _ => None,
        }
    }
}

/// What values a setting takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    /// `Bool`.
    Bool,
    /// `Int` within `min..=max`.
    Int {
        /// Smallest value.
        min: i64,
        /// Largest value.
        max: i64,
    },
    /// `Int`, one of these levels, lowest first.
    Level(&'static [i64]),
    /// `Text`, one of these ids.
    Choice(&'static [&'static str]),
    /// `Text`, the id or the name of an audio or video device as the OS gives
    /// it; empty follows the OS default.
    Device,
    /// `Text`, a colour as `#rrggbb` in lower case; empty follows the
    /// theme.
    Color,
    /// `Text`, a version the app keeps for itself; empty is none.
    Version,
}

/// Longest device id kept, in bytes.
pub const MAX_DEVICE_ID_BYTES: usize = 512;

/// The key groups. Each group has one `watch` in the store, so a consumer
/// wakes only for its own group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SettingGroup {
    /// Theme, text size, density, time and date format, accessibility.
    Appearance,
    /// Devices and levels.
    Voice,
    /// What messages show under their text.
    TextImages,
    /// Desktop notifications, sounds, badge.
    Notifications,
    /// The client's log and event log.
    Logs,
    /// How the app itself behaves: closing, developer tools.
    App,
}

impl SettingGroup {
    /// Every group, in screen order.
    pub const ALL: [Self; 6] = [
        Self::Appearance,
        Self::Voice,
        Self::TextImages,
        Self::Notifications,
        Self::Logs,
        Self::App,
    ];

    /// Position in [`Self::ALL`].
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Appearance => 0,
            Self::Voice => 1,
            Self::TextImages => 2,
            Self::Notifications => 3,
            Self::Logs => 4,
            Self::App => 5,
        }
    }
}

/// One declared setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingDef {
    /// Stable key, `group.name`.
    pub key: &'static str,
    /// Which watch carries it.
    pub group: SettingGroup,
    /// Valid values.
    pub kind: SettingKind,
    /// Value when the user has not changed it.
    pub default: SettingValue,
    /// Extra words the settings search matches (English), beside the label.
    pub keywords: &'static [&'static str],
}

impl SettingDef {
    /// The value if it is valid for this setting.
    #[must_use]
    pub fn check(&self, value: SettingValue) -> Option<SettingValue> {
        let ok = match (&self.kind, &value) {
            (SettingKind::Bool, SettingValue::Bool(_)) => true,
            (SettingKind::Int { min, max }, SettingValue::Int(i)) => (*min..=*max).contains(i),
            (SettingKind::Level(levels), SettingValue::Int(i)) => levels.contains(i),
            (SettingKind::Choice(ids), SettingValue::Text(t)) => ids.contains(&&**t),
            (SettingKind::Device, SettingValue::Text(t)) => {
                t.len() <= MAX_DEVICE_ID_BYTES && !t.chars().any(char::is_control)
            }
            (SettingKind::Color, SettingValue::Text(t)) => t.is_empty() || is_color(t),
            (SettingKind::Version, SettingValue::Text(t)) => {
                t.is_empty() || (t.len() <= 64 && semver::Version::parse(t).is_ok())
            }
            _ => false,
        };
        ok.then_some(value)
    }

    /// Reads a saved JSON value; `None` when it is not valid here.
    #[must_use]
    pub fn from_json(&self, value: &serde_json::Value) -> Option<SettingValue> {
        let v = match value {
            serde_json::Value::Bool(b) => SettingValue::Bool(*b),
            serde_json::Value::Number(n) => SettingValue::Int(n.as_i64()?),
            serde_json::Value::String(s) => SettingValue::Text(Arc::from(s.as_str())),
            _ => return None,
        };
        self.check(v)
    }
}

/// `#rrggbb`, lower case.
fn is_color(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|h| {
        h.len() == 6
            && h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// Built-in themes, as the current client names them; `system` follows the
/// OS light or dark mode.
pub const THEMES: &[&str] = &[
    "system",
    "dark",
    "neon-glow",
    "midnight",
    "gunmetal",
    "light",
];

/// `appearance.theme`.
pub const THEME: &str = "appearance.theme";
/// The theme of who has not picked one.
pub const DEFAULT_THEME: &str = "gunmetal";
/// `appearance.accent`: the user's accent colour, empty for the theme's own.
pub const ACCENT: &str = "appearance.accent";
/// `appearance.font_size` (px, as the current client's slider).
pub const FONT_SIZE: &str = "appearance.font_size";
/// `appearance.zoom` (percent): how large the whole window is drawn.
pub const ZOOM: &str = "appearance.zoom";
/// The zoom levels, as the current client's.
pub const ZOOM_LEVELS: &[i64] = &[50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200];
/// The zoom level that draws everything at its own size.
pub const DEFAULT_ZOOM: i64 = 100;
/// `appearance.density`: how message rows are laid out.
pub const DENSITY: &str = "appearance.density";
/// `appearance.time_format`.
pub const TIME_FORMAT: &str = "appearance.time_format";
/// `appearance.date_order`.
pub const DATE_ORDER: &str = "appearance.date_order";
/// `appearance.reduced_motion`.
pub const REDUCED_MOTION: &str = "appearance.reduced_motion";
/// `appearance.sync_os_motion`: less motion too when the OS asks for it.
pub const SYNC_OS_MOTION: &str = "appearance.sync_os_motion";
/// `appearance.high_contrast`.
pub const HIGH_CONTRAST: &str = "appearance.high_contrast";
/// `appearance.large_font`: raises the text size to at least 18 px.
pub const LARGE_FONT: &str = "appearance.large_font";
/// `appearance.underline_links`.
pub const UNDERLINE_LINKS: &str = "appearance.underline_links";
/// `appearance.saturation` (percent).
pub const SATURATION: &str = "appearance.saturation";
/// `appearance.role_colors`.
pub const ROLE_COLORS: &str = "appearance.role_colors";
/// `voice.input_device`.
pub const INPUT_DEVICE: &str = "voice.input_device";
/// `voice.output_device`.
pub const OUTPUT_DEVICE: &str = "voice.output_device";
/// `voice.camera_device`.
pub const CAMERA_DEVICE: &str = "voice.camera_device";
/// `voice.input_device_name`: what the picked one is called, for when it is
/// not connected ([`SettingsStore::device`](super::SettingsStore::device)).
pub const INPUT_DEVICE_NAME: &str = "voice.input_device_name";
/// `voice.output_device_name`: the same.
pub const OUTPUT_DEVICE_NAME: &str = "voice.output_device_name";
/// `voice.camera_device_name`: the same.
pub const CAMERA_DEVICE_NAME: &str = "voice.camera_device_name";
/// `voice.input_volume` (percent).
pub const INPUT_VOLUME: &str = "voice.input_volume";
/// `voice.output_volume` (percent).
pub const OUTPUT_VOLUME: &str = "voice.output_volume";
/// `voice.auto_sensitivity`: the engine decides when the microphone opens.
pub const AUTO_SENSITIVITY: &str = "voice.auto_sensitivity";
/// `voice.sensitivity` (0 strictest, 100 no gate), used when
/// [`AUTO_SENSITIVITY`] is off.
pub const SENSITIVITY: &str = "voice.sensitivity";
/// `voice.echo_cancellation`.
pub const ECHO_CANCELLATION: &str = "voice.echo_cancellation";
/// `voice.noise_suppression`.
pub const NOISE_SUPPRESSION: &str = "voice.noise_suppression";
/// `voice.enhanced_suppression` (works with [`NOISE_SUPPRESSION`] on).
pub const ENHANCED_SUPPRESSION: &str = "voice.enhanced_suppression";
/// `voice.voice_buffer_ms`: how far the sent voice runs behind the voice
/// gate, with [`ENHANCED_SUPPRESSION`] on.
pub const VOICE_BUFFER_MS: &str = "voice.voice_buffer_ms";
/// `voice.soft_speech`: more soft words open the voice gate, with
/// [`ENHANCED_SUPPRESSION`] on.
pub const SOFT_SPEECH: &str = "voice.soft_speech";
/// `voice.auto_gain`.
pub const AUTO_GAIN: &str = "voice.auto_gain";
/// `voice.camera_quality`.
pub const CAMERA_QUALITY: &str = "voice.camera_quality";
/// `voice.share_mode`: what matters most in a shared screen, `detail` or
/// `motion`; the picker starts with it, as with the next three.
pub const SHARE_MODE: &str = "voice.share_mode";
/// `voice.share_quality`.
pub const SHARE_QUALITY: &str = "voice.share_quality";
/// `voice.share_fps`: pictures a second.
pub const SHARE_FPS: &str = "voice.share_fps";
/// `voice.share_cursor`: the mouse pointer is in the picture.
pub const SHARE_CURSOR: &str = "voice.share_cursor";
/// `voice.share_copy`: a smaller copy goes out beside a shared screen.
pub const SHARE_COPY: &str = "voice.share_copy";
/// `voice.share_windows_picker`: Windows' own dialog picks what is shared.
/// The other systems do not look at it.
pub const SHARE_WINDOWS_PICKER: &str = "voice.share_windows_picker";
/// `voice.remember_muted_streams`: a shared screen that was muted is muted
/// the next time that person shares.
pub const REMEMBER_MUTED_STREAMS: &str = "voice.remember_muted_streams";
/// `voice.video_format`: the format video is sent in; `auto` leaves it to
/// the engine.
pub const VIDEO_FORMAT: &str = "voice.video_format";
/// `voice.auto_play_cameras`: cameras in a call play by themselves; off,
/// each waits for a click.
pub const AUTO_PLAY_CAMERAS: &str = "voice.auto_play_cameras";
/// `voice.mirror_camera`: the user sees their own camera as in a mirror;
/// others see it as it is.
pub const MIRROR_CAMERA: &str = "voice.mirror_camera";
/// `voice.graphics_card`: the card the app draws and plays video with, by
/// its [`crate::graphics::GraphicsCard`] id; empty leaves it to the system.
/// Applied at the next start.
pub const GRAPHICS_CARD: &str = "voice.graphics_card";
/// `voice.call_people`: the call view shows people without video.
pub const CALL_PEOPLE: &str = "voice.call_people";
/// `voice.call_self_camera`: it shows the user's own camera.
pub const CALL_SELF_CAMERA: &str = "voice.call_self_camera";
/// `voice.call_strip`: the strip with the people without video is open.
pub const CALL_STRIP: &str = "voice.call_strip";
/// `voice.call_chat`: the chat is beside the call.
pub const CALL_CHAT: &str = "voice.call_chat";
/// `voice.call_chat_width` (pixels).
pub const CALL_CHAT_WIDTH: &str = "voice.call_chat_width";
/// `voice.dm_call_height`: of the panel of a DM's call (pixels); 0 is its own.
pub const DM_CALL_HEIGHT: &str = "voice.dm_call_height";
/// `text_images.link_previews`: cards of linked pages.
pub const LINK_PREVIEWS: &str = "text_images.link_previews";
/// `text_images.embeds`: video cards.
pub const EMBEDS: &str = "text_images.embeds";
/// `text_images.inline_media`: linked images drawn in the chat.
pub const INLINE_MEDIA: &str = "text_images.inline_media";
/// `voice.input_mode`: when the microphone sends, [`VOICE_ACTIVITY`] or
/// [`PUSH_TO_TALK`].
pub const INPUT_MODE: &str = "voice.input_mode";
/// [`INPUT_MODE`]: while the user speaks.
pub const VOICE_ACTIVITY: &str = "voice_activity";
/// [`INPUT_MODE`]: while the push-to-talk key is down.
pub const PUSH_TO_TALK: &str = "push_to_talk";
/// `voice.push_to_talk_key`, as a Windows virtual-key code; 0 is no key.
pub const PUSH_TO_TALK_KEY: &str = "voice.push_to_talk_key";
/// `voice.push_to_talk_release_ms`: how long the microphone keeps sending
/// after the key goes up.
pub const PUSH_TO_TALK_RELEASE_MS: &str = "voice.push_to_talk_release_ms";
/// `voice.mute_key`: with Ctrl+Shift, as a Windows virtual-key code.
pub const MUTE_KEY: &str = "voice.mute_key";
/// `voice.deafen_key`: as [`MUTE_KEY`].
pub const DEAFEN_KEY: &str = "voice.deafen_key";
/// `voice.disconnect_key`: leaves the call, in our own window only. These
/// keys are stored as [`crate::keybinds::KeyCombo`] codes; 0 is no key.
pub const DISCONNECT_KEY: &str = "voice.disconnect_key";
/// `voice.streamer_key`: turns streamer mode on and off.
pub const STREAMER_KEY: &str = "voice.streamer_key";
/// `app.key_search`: searches the messages.
pub const SEARCH_KEY: &str = "app.key_search";
/// `app.key_upload`: chooses files to upload.
pub const UPLOAD_KEY: &str = "app.key_upload";
/// `app.key_emoji`: the emoji picker.
pub const EMOJI_KEY: &str = "app.key_emoji";
/// `app.key_gif`: the GIF picker.
pub const GIF_KEY: &str = "app.key_gif";
/// `app.key_camera`: the camera on or off.
pub const CAMERA_KEY: &str = "app.key_camera";
/// `app.key_screen_share`: shares a screen, or stops.
pub const SCREEN_SHARE_KEY: &str = "app.key_screen_share";
/// `voice.keys_bound`: the desktop's portal holds the voice keys, so the
/// next start asks for them again. No page shows it.
pub const KEYS_BOUND: &str = "voice.keys_bound";
/// `voice.self_muted`: the user's own mute, kept for the next start. No page
/// shows it, nor the two below.
pub const SELF_MUTED: &str = "voice.self_muted";
/// `voice.self_deafened`: the user's own deafen.
pub const SELF_DEAFENED: &str = "voice.self_deafened";
/// `voice.muted_before_deafen`: undeafening keeps the mute.
pub const MUTED_BEFORE_DEAFEN: &str = "voice.muted_before_deafen";
/// `text_images.animate_gifs`: GIFs and stickers play by themselves.
pub const ANIMATE_GIFS: &str = "text_images.animate_gifs";
/// `text_images.animate_emoji`: a server's moving emoji play.
pub const ANIMATE_EMOJI: &str = "text_images.animate_emoji";
/// `text_images.send_gifs_at_once`: a picked GIF goes out as a message of
/// its own instead of waiting in the message box.
pub const SEND_GIFS_AT_ONCE: &str = "text_images.send_gifs_at_once";
/// `text_images.emoji_button`: the message box shows its emoji button.
pub const EMOJI_BUTTON: &str = "text_images.emoji_button";
/// `text_images.sticker_button`: the same for stickers.
pub const STICKER_BUTTON: &str = "text_images.sticker_button";
/// `text_images.gif_button`: the same for GIFs.
pub const GIF_BUTTON: &str = "text_images.gif_button";
/// `text_images.poll_button`: the "+" of a message box has "Create a poll".
pub const POLL_BUTTON: &str = "text_images.poll_button";
/// `text_images.voice_button`: the message box shows its microphone button.
pub const VOICE_BUTTON: &str = "text_images.voice_button";
/// `text_images.forum_layout`: how a forum lays out its posts. Set on the
/// forum itself, as the next one; no page shows them.
pub const FORUM_LAYOUT: &str = "text_images.forum_layout";
/// [`FORUM_LAYOUT`]: cards.
pub const FORUM_CARDS: &str = "cards";
/// [`FORUM_LAYOUT`]: a list with columns.
pub const FORUM_LIST: &str = "list";
/// [`FORUM_LAYOUT`]: a narrow list beside the open post.
pub const FORUM_READER: &str = "reader";
/// [`FORUM_LAYOUT`]: wide blocks under each other.
pub const FORUM_FEED: &str = "feed";
/// `text_images.forum_guidelines`: a forum's guidelines are open.
pub const FORUM_GUIDELINES: &str = "text_images.forum_guidelines";
/// `notifications.desktop`.
pub const DESKTOP_NOTIFICATIONS: &str = "notifications.desktop";
/// `notifications.suppress_everyone`: `@everyone` and `@here` do not alert.
pub const SUPPRESS_EVERYONE: &str = "notifications.suppress_everyone";
/// `notifications.level`: how much a server without a level of its own may
/// interrupt.
pub const NOTIFICATION_LEVEL: &str = "notifications.level";
/// `notifications.sound_volume` (percent; 100 is the sounds' own level).
pub const SOUND_VOLUME: &str = "notifications.sound_volume";
/// `notifications.sound_style`.
pub const SOUND_STYLE: &str = "notifications.sound_style";
/// `notifications.sounds_messages`: the chimes of messages, all of them.
pub const SOUNDS_MESSAGES: &str = "notifications.sounds_messages";
/// `notifications.sounds_calls`: the sounds of a call that rings.
pub const SOUNDS_CALLS: &str = "notifications.sounds_calls";
/// `notifications.sounds_voice`: the sounds of the call the user is in.
pub const SOUNDS_VOICE: &str = "notifications.sounds_voice";
/// `notifications.sound_message`: the chime of a new message.
pub const SOUND_MESSAGE: &str = "notifications.sound_message";
/// `notifications.sound_mention`: the chime of a mention.
pub const SOUND_MENTION: &str = "notifications.sound_mention";
/// `notifications.sound_ring`: somebody calls the user.
pub const SOUND_RING: &str = "notifications.sound_ring";
/// `notifications.sound_ringback`: the user's own call rings at the others,
/// or ends without an answer.
pub const SOUND_RINGBACK: &str = "notifications.sound_ringback";
/// `notifications.sound_join_leave`: joins, leaves and moves in a call.
pub const SOUND_JOIN_LEAVE: &str = "notifications.sound_join_leave";
/// `notifications.sound_mute_deafen`: the user's own mute and deafen.
pub const SOUND_MUTE_DEAFEN: &str = "notifications.sound_mute_deafen";
/// `notifications.sound_push_to_talk`: the push-to-talk key opening and
/// closing the microphone; off at first.
pub const SOUND_TALK: &str = "notifications.sound_push_to_talk";
/// `notifications.sound_stream`: shared screens in the call, and who watches
/// the user's own.
pub const SOUND_STREAM: &str = "notifications.sound_stream";
/// `notifications.sound_connection`: the call dropping and coming back.
pub const SOUND_CONNECTION: &str = "notifications.sound_connection";
/// `notifications.flash_taskbar`.
pub const FLASH_TASKBAR: &str = "notifications.flash_taskbar";
/// `notifications.unread_badge`.
pub const UNREAD_BADGE: &str = "notifications.unread_badge";
/// Whether closing the window keeps the app in the tray.
pub const CLOSE_TO_TRAY: &str = "app.close_to_tray";
/// Whether a start at login leaves the window in the tray.
pub const START_MINIMIZED: &str = "app.start_minimized";
/// `app.update_checks`: ask GitHub for newer versions now and then.
pub const UPDATE_CHECKS: &str = "app.update_checks";
/// `app.update_notice`: whether the user was told of [`UPDATE_CHECKS`].
pub const UPDATE_NOTICE: &str = "app.update_notice";
/// `app.seen_version`: the version that ran last, for "What's new".
pub const SEEN_VERSION: &str = "app.seen_version";
/// `app.feedback`: whether the card that asks for feedback is due.
pub const FEEDBACK: &str = "app.feedback";
/// Whether menus offer to copy ids.
pub const DEVELOPER_MODE: &str = "app.developer_mode";
/// `app.streamer_mode`: the user switched streamer mode on.
pub const STREAMER_MODE: &str = "app.streamer_mode";
/// `app.streamer_on_share`: it is on while this device shares its screen.
pub const STREAMER_ON_SHARE: &str = "app.streamer_on_share";
/// `app.streamer_on_obs`: it is on while a streaming program runs.
pub const STREAMER_ON_OBS: &str = "app.streamer_on_obs";
/// `app.status`: the status last chosen on this computer, for every server.
/// No page shows it, nor the two below.
pub const STATUS: &str = "app.status";
/// `app.status_until`: when Online comes back, Unix ms; 0 is never.
pub const STATUS_UNTIL: &str = "app.status_until";
/// `app.status_chosen`: when it was chosen, Unix ms; 0 before the first.
pub const STATUS_CHOSEN: &str = "app.status_chosen";
/// `app.share_game`: others see which game the user plays.
pub const SHARE_GAME: &str = "app.share_game";
/// `app.share_music`: others see which song the user listens to.
pub const SHARE_MUSIC: &str = "app.share_music";

/// `logs.min_level`: the least serious lines the log takes.
pub const LOG_MIN_LEVEL: &str = "logs.min_level";
/// `logs.show`: the one level the log view shows, or `all`.
pub const LOG_SHOW: &str = "logs.show";
/// `logs.events`: keep the diagnostic event log.
pub const EVENT_LOG: &str = "logs.events";
/// `logs.share_test`: a test mode for the next shared screen; `legacy` is
/// none.
pub const SHARE_TEST: &str = "logs.share_test";

/// The widths of the chat beside a call.
const CHAT_WIDTHS: SettingKind = SettingKind::Int {
    min: 240,
    max: 1200,
};

const fn def(
    key: &'static str,
    group: SettingGroup,
    kind: SettingKind,
    default: SettingValue,
    keywords: &'static [&'static str],
) -> SettingDef {
    SettingDef {
        key,
        group,
        kind,
        default,
        keywords,
    }
}

/// A switch of Voice & Video.
const fn switch(key: &'static str, on: bool, keywords: &'static [&'static str]) -> SettingDef {
    let on = SettingValue::Bool(on);
    def(key, SettingGroup::Voice, SettingKind::Bool, on, keywords)
}

/// The switch of a sound (UI-37).
const fn sound(key: &'static str, on: bool, keywords: &'static [&'static str]) -> SettingDef {
    let (group, on) = (SettingGroup::Notifications, SettingValue::Bool(on));
    def(key, group, SettingKind::Bool, on, keywords)
}

fn text(s: &'static str) -> SettingValue {
    SettingValue::Text(Arc::from(s))
}

const fn voice_range(
    key: &'static str,
    (min, max): (i64, i64),
    standard: i64,
    keywords: &'static [&'static str],
) -> SettingDef {
    let (group, kind) = (SettingGroup::Voice, SettingKind::Int { min, max });
    def(key, group, kind, SettingValue::Int(standard), keywords)
}

fn device(key: &'static str, keywords: &'static [&'static str]) -> SettingDef {
    let (group, kind) = (SettingGroup::Voice, SettingKind::Device);
    def(key, group, kind, text(""), keywords)
}

/// Every setting, in screen order.
#[must_use]
pub fn all() -> &'static [SettingDef] {
    use SettingGroup::{App, Appearance, Logs, Notifications, TextImages, Voice};
    use SettingKind::{Bool, Choice, Color, Int, Level};
    static ALL: std::sync::OnceLock<Vec<SettingDef>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = vec![
            def(
                THEME,
                Appearance,
                Choice(THEMES),
                text(DEFAULT_THEME),
                &["colour", "color", "dark", "light"],
            ),
            def(
                ACCENT,
                Appearance,
                Color,
                text(""),
                &["colour", "color", "highlight"],
            ),
            def(
                FONT_SIZE,
                Appearance,
                Int { min: 12, max: 20 },
                SettingValue::Int(16),
                &["text", "zoom", "scale"],
            ),
            def(
                ZOOM,
                Appearance,
                Level(ZOOM_LEVELS),
                SettingValue::Int(DEFAULT_ZOOM),
                &["scale", "size", "bigger", "smaller"],
            ),
            def(
                DENSITY,
                Appearance,
                Choice(&["cosy", "compact", "log"]),
                text("log"),
                &["compact", "spacing", "messages"],
            ),
            def(
                TIME_FORMAT,
                Appearance,
                Choice(&["auto", "12h", "24h"]),
                text("auto"),
                &["clock", "hour"],
            ),
            def(
                DATE_ORDER,
                Appearance,
                Choice(&["auto", "dmy", "mdy", "ymd"]),
                text("auto"),
                &["date", "day", "month"],
            ),
            def(
                REDUCED_MOTION,
                Appearance,
                Bool,
                SettingValue::Bool(false),
                &["animation", "motion"],
            ),
            def(
                SYNC_OS_MOTION,
                Appearance,
                Bool,
                SettingValue::Bool(true),
                &["animation", "system"],
            ),
            def(
                HIGH_CONTRAST,
                Appearance,
                Bool,
                SettingValue::Bool(false),
                &["readable", "contrast"],
            ),
            def(
                LARGE_FONT,
                Appearance,
                Bool,
                SettingValue::Bool(false),
                &["text", "bigger"],
            ),
            def(
                UNDERLINE_LINKS,
                Appearance,
                Bool,
                SettingValue::Bool(false),
                &["url", "link"],
            ),
            def(
                SATURATION,
                Appearance,
                Int { min: 0, max: 100 },
                SettingValue::Int(100),
                &["colour", "color", "vivid"],
            ),
            def(
                ROLE_COLORS,
                Appearance,
                Bool,
                SettingValue::Bool(true),
                &["colour", "names", "usernames"],
            ),
            device(INPUT_DEVICE, &["microphone", "mic"]),
            device(OUTPUT_DEVICE, &["speakers", "headphones", "headset"]),
            device(CAMERA_DEVICE, &["webcam", "video"]),
            voice_range(INPUT_VOLUME, (0, 200), 100, &["microphone", "gain"]),
            voice_range(OUTPUT_VOLUME, (0, 200), 100, &["speakers", "loudness"]),
            def(
                AUTO_SENSITIVITY,
                Voice,
                Bool,
                SettingValue::Bool(true),
                &["microphone", "gate", "threshold", "automatic"],
            ),
            def(
                SENSITIVITY,
                Voice,
                Int { min: 0, max: 100 },
                SettingValue::Int(50),
                &["microphone", "gate", "threshold"],
            ),
            def(
                ECHO_CANCELLATION,
                Voice,
                Bool,
                SettingValue::Bool(true),
                &["microphone", "feedback"],
            ),
            def(
                NOISE_SUPPRESSION,
                Voice,
                Bool,
                SettingValue::Bool(true),
                &["microphone", "background"],
            ),
            def(
                ENHANCED_SUPPRESSION,
                Voice,
                Bool,
                SettingValue::Bool(false),
                &["microphone", "noise", "keyboard", "pets"],
            ),
            voice_range(
                VOICE_BUFFER_MS,
                (0, 300),
                100,
                &["microphone", "delay", "latency", "noise", "short words"],
            ),
            def(
                SOFT_SPEECH,
                Voice,
                Bool,
                SettingValue::Bool(true),
                &["microphone", "noise", "quiet", "short words", "coughs"],
            ),
            def(
                AUTO_GAIN,
                Voice,
                Bool,
                SettingValue::Bool(true),
                &["microphone", "volume", "automatic"],
            ),
            def(
                CAMERA_QUALITY,
                Voice,
                Choice(&["low", "medium", "high", "source"]),
                text("medium"),
                &[
                    "webcam",
                    "video",
                    "resolution",
                    "360p",
                    "720p",
                    "1080p",
                    "4k",
                ],
            ),
            def(
                SHARE_MODE,
                Voice,
                Choice(&["detail", "motion"]),
                text("detail"),
                &["screen", "share", "stream", "text", "game"],
            ),
            def(
                SHARE_QUALITY,
                Voice,
                Choice(&["low", "medium", "high", "source"]),
                text("high"),
                &["screen", "share", "stream", "resolution", "720p", "1080p"],
            ),
            def(
                SHARE_FPS,
                Voice,
                Choice(&["15", "30", "60"]),
                text("30"),
                &["screen", "share", "stream", "smooth", "motion"],
            ),
            switch(
                SHARE_CURSOR,
                true,
                &["screen", "share", "stream", "mouse", "pointer"],
            ),
            switch(
                SHARE_COPY,
                false,
                &["screen", "share", "stream", "simulcast", "slow"],
            ),
            switch(
                SHARE_WINDOWS_PICKER,
                false,
                &["screen", "share", "stream", "source"],
            ),
            switch(
                REMEMBER_MUTED_STREAMS,
                false,
                &["screen", "share", "volume", "silent"],
            ),
            def(
                VIDEO_FORMAT,
                Voice,
                Choice(&["auto", "vp8", "h264", "vp9"]),
                text("auto"),
                &["codec", "encoder", "camera"],
            ),
            switch(AUTO_PLAY_CAMERAS, true, &["webcam", "video", "data"]),
            def(
                MIRROR_CAMERA,
                Voice,
                Bool,
                SettingValue::Bool(false),
                &["webcam", "video", "flip"],
            ),
            device(GRAPHICS_CARD, &["gpu", "video", "hardware"]),
            def(
                CALL_PEOPLE,
                Voice,
                Bool,
                SettingValue::Bool(true),
                &["call", "participants"],
            ),
            def(
                CALL_SELF_CAMERA,
                Voice,
                Bool,
                SettingValue::Bool(true),
                &["call", "webcam", "own"],
            ),
            def(
                CALL_STRIP,
                Voice,
                Bool,
                SettingValue::Bool(true),
                &["call", "participants"],
            ),
            def(
                CALL_CHAT,
                Voice,
                Bool,
                SettingValue::Bool(true),
                &["call", "messages"],
            ),
            def(
                CALL_CHAT_WIDTH,
                Voice,
                CHAT_WIDTHS,
                SettingValue::Int(360),
                &["call", "messages"],
            ),
            def(
                DM_CALL_HEIGHT,
                Voice,
                Int { min: 0, max: 2000 },
                SettingValue::Int(0),
                &["call", "messages"],
            ),
            def(
                LINK_PREVIEWS,
                TextImages,
                Bool,
                SettingValue::Bool(true),
                &["website", "url", "card"],
            ),
            def(
                EMBEDS,
                TextImages,
                Bool,
                SettingValue::Bool(true),
                &["video", "youtube"],
            ),
            def(
                INLINE_MEDIA,
                TextImages,
                Bool,
                SettingValue::Bool(true),
                &["pictures", "photos", "gif"],
            ),
            def(
                ANIMATE_GIFS,
                TextImages,
                Bool,
                SettingValue::Bool(true),
                &["animation", "stickers", "motion", "autoplay"],
            ),
            def(
                ANIMATE_EMOJI,
                TextImages,
                Bool,
                SettingValue::Bool(true),
                &["animation", "motion", "autoplay"],
            ),
            def(
                SEND_GIFS_AT_ONCE,
                TextImages,
                Bool,
                SettingValue::Bool(false),
                &["klipy", "immediately"],
            ),
            def(
                EMOJI_BUTTON,
                TextImages,
                Bool,
                SettingValue::Bool(true),
                &["chat bar", "smiley", "hide"],
            ),
            def(
                STICKER_BUTTON,
                TextImages,
                Bool,
                SettingValue::Bool(true),
                &["chat bar", "hide"],
            ),
            def(
                GIF_BUTTON,
                TextImages,
                Bool,
                SettingValue::Bool(true),
                &["chat bar", "klipy", "hide"],
            ),
            def(
                POLL_BUTTON,
                TextImages,
                Bool,
                SettingValue::Bool(true),
                &["chat bar", "vote", "hide"],
            ),
            def(
                VOICE_BUTTON,
                TextImages,
                Bool,
                SettingValue::Bool(true),
                &["chat bar", "microphone", "record", "hide"],
            ),
            def(
                FORUM_LAYOUT,
                TextImages,
                Choice(&[FORUM_CARDS, FORUM_LIST, FORUM_READER, FORUM_FEED]),
                text(FORUM_LIST),
                &[],
            ),
            def(
                FORUM_GUIDELINES,
                TextImages,
                Bool,
                SettingValue::Bool(true),
                &[],
            ),
            def(
                INPUT_MODE,
                Voice,
                Choice(&[VOICE_ACTIVITY, PUSH_TO_TALK]),
                text(VOICE_ACTIVITY),
                &["push to talk", "ptt", "voice activity"],
            ),
            def(
                PUSH_TO_TALK_KEY,
                Voice,
                Int { min: 0, max: 255 },
                SettingValue::Int(0),
                &["ptt", "shortcut", "hotkey", "keybind"],
            ),
            def(
                PUSH_TO_TALK_RELEASE_MS,
                Voice,
                Int { min: 0, max: 2000 },
                SettingValue::Int(20),
                &["ptt", "delay"],
            ),
            def(
                MUTE_KEY,
                Voice,
                Int { min: 1, max: 255 },
                SettingValue::Int(0x4D),
                &["shortcut", "hotkey", "keybind"],
            ),
            def(
                DEAFEN_KEY,
                Voice,
                Int { min: 1, max: 255 },
                SettingValue::Int(0x44),
                &["shortcut", "hotkey", "keybind"],
            ),
            def(KEYS_BOUND, Voice, Bool, SettingValue::Bool(false), &[]),
            def(SELF_MUTED, Voice, Bool, SettingValue::Bool(false), &[]),
            def(SELF_DEAFENED, Voice, Bool, SettingValue::Bool(false), &[]),
            def(
                MUTED_BEFORE_DEAFEN,
                Voice,
                Bool,
                SettingValue::Bool(false),
                &[],
            ),
            def(
                DESKTOP_NOTIFICATIONS,
                Notifications,
                Bool,
                SettingValue::Bool(true),
                &["popup", "toast"],
            ),
            def(
                NOTIFICATION_LEVEL,
                Notifications,
                Choice(&["all", "mentions", "nothing"]),
                text("mentions"),
                &["alerts", "mentions", "quiet", "server"],
            ),
            def(
                FLASH_TASKBAR,
                Notifications,
                Bool,
                SettingValue::Bool(true),
                &["taskbar", "blink"],
            ),
            def(
                SUPPRESS_EVERYONE,
                Notifications,
                Bool,
                SettingValue::Bool(false),
                &["@everyone", "@here", "mention"],
            ),
            def(
                UNREAD_BADGE,
                Notifications,
                Bool,
                SettingValue::Bool(true),
                &["badge", "tray", "count"],
            ),
            def(
                SOUND_VOLUME,
                Notifications,
                Int { min: 0, max: 100 },
                SettingValue::Int(100),
                &["loudness"],
            ),
            def(
                SOUND_STYLE,
                Notifications,
                Choice(&["modern", "classic"]),
                text("modern"),
                &["modern", "classic", "tones"],
            ),
            sound(SOUNDS_MESSAGES, true, &["ping", "chime", "mute"]),
            sound(SOUNDS_CALLS, true, &["ringtone", "phone"]),
            sound(SOUNDS_VOICE, true, &["voice", "call"]),
            sound(SOUND_MESSAGE, true, &["ping", "chime"]),
            sound(SOUND_MENTION, true, &["ping", "chime"]),
            sound(SOUND_RING, true, &["call", "ringtone", "phone"]),
            sound(SOUND_RINGBACK, true, &["call", "calling", "phone"]),
            sound(SOUND_JOIN_LEAVE, true, &["voice", "call"]),
            sound(SOUND_MUTE_DEAFEN, true, &["voice", "microphone"]),
            sound(SOUND_TALK, false, &["ptt", "voice", "microphone"]),
            sound(
                SOUND_STREAM,
                true,
                &["voice", "call", "share", "screen", "viewers"],
            ),
            sound(SOUND_CONNECTION, true, &["voice", "call"]),
            def(
                LOG_MIN_LEVEL,
                Logs,
                Choice(&["debug", "info", "warn", "error"]),
                text("info"),
                &["debug", "verbose", "troubleshoot"],
            ),
            def(
                LOG_SHOW,
                Logs,
                Choice(&["all", "info", "warn", "error"]),
                text("all"),
                &["filter", "errors", "warnings"],
            ),
            def(
                EVENT_LOG,
                Logs,
                Bool,
                SettingValue::Bool(true),
                &["diagnostics", "record", "history"],
            ),
            def(
                SHARE_TEST,
                Logs,
                Choice(&[
                    "legacy",
                    "detail-resolution",
                    "detail-balanced",
                    "detail-framerate",
                    "motion-resolution",
                    "motion-balanced",
                    "motion-framerate",
                ]),
                text("legacy"),
                &["stream", "sharing", "degradation"],
            ),
            def(
                CLOSE_TO_TRAY,
                App,
                Bool,
                SettingValue::Bool(true),
                &["minimize", "quit", "background"],
            ),
            def(
                START_MINIMIZED,
                App,
                Bool,
                SettingValue::Bool(false),
                &["hidden", "startup", "login", "background"],
            ),
            def(
                UPDATE_CHECKS,
                App,
                Bool,
                SettingValue::Bool(true),
                &["update", "upgrade", "version", "github"],
            ),
            def(
                DEVELOPER_MODE,
                App,
                Bool,
                SettingValue::Bool(false),
                &["copy id", "debug"],
            ),
            def(
                STREAMER_MODE,
                App,
                Bool,
                SettingValue::Bool(false),
                &["stream", "hide", "privacy", "address"],
            ),
            def(
                STREAMER_ON_SHARE,
                App,
                Bool,
                SettingValue::Bool(true),
                &["stream", "screen share", "automatic"],
            ),
            def(
                STREAMER_ON_OBS,
                App,
                Bool,
                SettingValue::Bool(true),
                &["stream", "streamlabs", "xsplit", "record", "automatic"],
            ),
        ];
        all.extend(keys::keys());
        all.extend(shared::shared());
        all.extend(unlisted::unlisted());
        all
    })
}

/// The declaration of `key`.
#[must_use]
pub fn find(key: &str) -> Option<&'static SettingDef> {
    all().iter().find(|d| d.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every value a setting may have been saved with; of a range, the ends.
    fn values(def: &SettingDef) -> Vec<serde_json::Value> {
        match &def.kind {
            SettingKind::Bool => vec![true.into(), false.into()],
            SettingKind::Int { min, max } => vec![(*min).into(), (*max).into()],
            SettingKind::Level(levels) => levels.iter().map(|l| (*l).into()).collect(),
            SettingKind::Choice(ids) => ids.iter().map(|id| (*id).into()).collect(),
            SettingKind::Device => vec!["usb-1".into(), "".into()],
            SettingKind::Color => vec!["#7c5cff".into(), "".into()],
            SettingKind::Version => vec!["1.2.3".into(), "".into()],
        }
    }

    // `saved_values.json` holds every key and value a settings.json may have
    // (D-553). A setting that is new is added there. One that is renamed or
    // loses a value keeps its old line and needs a migration, or the choice
    // of everyone who made it is gone. Until the first release a line may
    // simply go.
    #[test]
    fn a_saved_setting_is_still_understood() {
        let saved: std::collections::BTreeMap<String, Vec<serde_json::Value>> =
            serde_json::from_str(include_str!("saved_values.json")).unwrap();
        for (key, values) in &saved {
            let def = find(key).unwrap_or_else(|| panic!("no setting `{key}` any more"));
            for value in values {
                assert!(def.from_json(value).is_some(), "`{key}` refuses {value}");
            }
        }
        for def in all() {
            let known = saved.get(def.key).map(Vec::as_slice).unwrap_or_default();
            let new: Vec<_> = values(def)
                .into_iter()
                .filter(|v| !known.contains(v))
                .collect();
            assert!(
                new.is_empty(),
                "add to saved_values.json: `{}` {new:?}",
                def.key
            );
        }
    }

    #[test]
    fn keys_are_unique_named_by_group_and_defaults_are_valid() {
        let mut seen = std::collections::BTreeSet::new();
        for d in all() {
            assert!(seen.insert(d.key), "{} declared twice", d.key);
            let prefix = match d.group {
                SettingGroup::Appearance => "appearance.",
                SettingGroup::Voice => "voice.",
                SettingGroup::TextImages => "text_images.",
                SettingGroup::Notifications => "notifications.",
                SettingGroup::Logs => "logs.",
                SettingGroup::App => "app.",
            };
            assert!(d.key.starts_with(prefix), "{} is not in its group", d.key);
            assert!(
                d.key.len() <= owncord_persist::MAX_SETTINGS_KEY_BYTES,
                "{}",
                d.key
            );
            assert_eq!(
                d.check(d.default.clone()),
                Some(d.default.clone()),
                "{}",
                d.key
            );
        }
        for (i, g) in SettingGroup::ALL.iter().enumerate() {
            assert_eq!(g.index(), i);
        }
    }

    #[test]
    fn values_out_of_range_or_of_the_wrong_kind_are_refused() {
        let size = find(FONT_SIZE).unwrap();
        assert!(size.check(SettingValue::Int(11)).is_none());
        assert!(size.check(SettingValue::Int(21)).is_none());
        assert!(size.check(SettingValue::Bool(true)).is_none());
        assert!(size.from_json(&serde_json::json!(1000)).is_none());
        assert!(size.from_json(&serde_json::json!(14.5)).is_none());
        let zoom = find(ZOOM).unwrap();
        assert!(zoom.from_json(&serde_json::json!(125)).is_some());
        for bad in [0, 49, 120, 201] {
            assert!(zoom.from_json(&serde_json::json!(bad)).is_none(), "{bad}");
        }
        let theme = find(THEME).unwrap();
        assert!(theme.from_json(&serde_json::json!("hotdog")).is_none());
        assert_eq!(
            theme.from_json(&serde_json::json!("midnight")),
            Some(SettingValue::Text(Arc::from("midnight")))
        );
        let accent = find(ACCENT).unwrap();
        for good in ["", "#ff7a45"] {
            assert!(accent.check(text(good)).is_some(), "{good}");
        }
        for bad in ["#FF7A45", "ff7a45", "#ff7a4", "#ff7a4g", "#ff7a45ff", "red"] {
            assert!(accent.check(text(bad)).is_none(), "{bad}");
        }
        let seen = find(SEEN_VERSION).unwrap();
        for (version, ok) in [("", true), ("1.2.0", true), ("1.2", false), ("new", false)] {
            assert_eq!(seen.check(text(version)).is_some(), ok, "{version}");
        }
        let mic = find(INPUT_DEVICE).unwrap();
        assert!(
            mic.check(SettingValue::Text(Arc::from("a\u{0}b")))
                .is_none()
        );
        assert!(
            mic.check(SettingValue::Text(Arc::from(
                "x".repeat(MAX_DEVICE_ID_BYTES + 1)
            )))
            .is_none()
        );
    }
}
