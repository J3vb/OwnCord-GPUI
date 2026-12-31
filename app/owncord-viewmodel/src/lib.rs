//! `owncord-viewmodel` (L4).
//!
//! Owns: GPUI entities per domain slice, applying `Delta`s; presentation-
//! derived data per window (author grouping, local times); `Navigator` and
//! `VisiblePanes`.
//!
//! Never: No widgets, no layout.
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4.
//!
//! Each view model is a plain struct with its own tests; [`ViewModels`]
//! holds them as GPUI entities and routes delta groups to them, notifying
//! only the ones that changed.

mod call;
mod channels;
mod conversation;
mod device_label;
mod direct;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;
mod forums;
mod media;
mod models;
mod navigator;
mod people;
mod revision;
pub mod search;
mod servers;
pub mod time;

pub use call::chimes as voice_sounds;
pub use call::link as call_link;
pub use conversation::autocomplete;
pub use conversation::emoji_catalog;
pub use conversation::forward;
pub use conversation::thread_pages;
pub use media::embeds;
pub use media::files;
pub use media::image_view;
pub use media::layout as media_layout;
pub use media::pages as media_pages;
pub use owncord_text::slash;
pub use people::groups as member_groups;
pub use people::members as member_list;
pub use people::profile;
pub use search::suggest as search_suggest;
pub use servers::invites;

pub use call::chimes::VoiceSounds;
pub use call::controls::{Moderation, SelfVoice, Talk, VoiceControl};
pub use call::dm_calls::{CallMark, DmCallView, DmCalls, Unanswered, call_channel, call_minutes};
pub use call::grid::{Attendance, CallGrid, CallPerson, CallViewChoices, StreamEnded};
pub use call::held::{
    CallExtra, IdentityAsk, JoinBy, KeyReview, OwnMic, PasswordProblem, VoiceCall, WhyOff,
};
pub use call::identity::{KeyLine, Shield, ShieldKind, ShieldOpens, key_lines};
pub use call::link::CallLink;
pub use call::panel::{
    CallFailure, CallPing, CallQuality, PanelPhase, VoicePanel, format_call_timer,
};
pub use call::room_info::{RoomInfo, StreamKind};
pub use call::stage::{PeoplePlace, TileKey};
pub use call::tile_pack::{PackRect, TileSize};
pub use channels::activity::{Activity, Quiet};
pub use channels::main_content::MainContent;
pub use channels::notify_levels::NotifyLevels;
pub use channels::sidebar_pins::SidebarPins;
pub use channels::tree::{
    ChannelDraft, ChannelGroup, ChannelSpot, ChannelTree, Doing, GroupKey, ModeratorAct, Silence,
    VoiceParticipant, step_in,
};
pub use conversation::blocked_runs::Fold;
pub use conversation::composer_draft::{ComposerDrafts, Draft, DraftKey, DraftReply};
pub use conversation::emoji_catalog::{EmojiCatalog, EmojiGroup, RecentEmoji, SkinTone};
pub use conversation::forms::{PollForm, PostAnswers, PostForm};
pub use conversation::pins::PinChanges;
pub use conversation::places::{Anchor, Places};
pub use conversation::threads::ThreadList;
pub use conversation::visit::{OpenAt, UnreadBar, Visit};
pub use conversation::window::{JumpTo, ListChange, MessageWindow, WindowRow};
pub use device_label::{DeviceLabel, device_label};
pub use direct::messages::{DirectMessages, DmEntry};
pub use direct::requests::DmRequests;
pub use direct::tabs::moved_to;
pub use direct::view::DirectTab;
pub use forums::pages::{ForumFoot, ForumPages, ForumPosts, MAX_TAG_FILTERS};
pub use forums::settings::{ForumEditor, ForumProblem, TagDraft, TagKey};
pub use forums::view::{ForumChoices, ForumLayout};
pub use media::layout::{Mosaic, Tile, is_picture};
pub use models::{Audience, DmPane, ENDED_COVER, ViewModels, start_pump};
pub use navigator::{
    ComeBack, GonePlace, Navigator, OnConnect, OnScreen, Popout, Route, RouteKind,
};
pub use people::blocks::{Blocks, ShownAgain};
pub use people::groups::{GroupEntry, GroupKind, MemberGroup};
pub use people::members::{Member, MemberList};
pub use people::moderation::ModerationSignals;
pub use people::rights::{Right, Rights};
pub use revision::Revision;
pub use search::{
    FilterChip, HitGroup, MIN_QUERY_CHARS, Preview, SearchResults, SearchStatus, SearchTicket,
    StandIns, filter_chips, hit_preview, hit_time, is_searchable, one_plain_line, plain_line,
    remove_filter,
};
pub use servers::layout::{FoldedRow, Layout};
pub use servers::list::{
    ConnectionBadge, KeptSignIn, Lost, Refusal, ServerEntry, ServerList, SessionEnd,
};
pub use servers::settings_tab::{SettingsGroup, SettingsTab};
pub use servers::tab_order::{
    FOLDER_COLORS, FolderSlot, Side, TabEdit, TabItem, TabSlot, arranged,
};
pub use time::formats::{ClockCycle, DateOrder, TimeFormats};
pub use time::server::{parse_server_time, server_date, server_time_label};
pub use time::told::told_times;
pub use time::{
    DayLabel, RelUnit, TimeLabel, clock, local_time, log_time, now_unix, now_unix_ms,
    parse_rfc3339, relative, today, until_tomorrow,
};

pub use call::channel::{
    VoiceChannelInfo, VoiceModeration, can_drag, session_timer, voice_channel_info,
    voice_moderation,
};

/// Local date and time of a row, as the view models compute it.
pub use jiff::civil::{Date, DateTime};
/// Re-exported so the app reads time zones without naming `jiff`.
pub use jiff::tz::{TimeZone, reset_system_time_zone_cache};
