//! `owncord-viewmodel` (L4).
//!
//! Owns: GPUI entities per domain slice, applying `Delta`s; presentation-
//! derived data per window (author grouping, local times); `Navigator` and
//! `VisiblePanes`.
//!
//! Never: No widgets, no layout.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.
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
pub mod revision;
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

pub use call::chimes::{CallHeard, VoiceSounds};
pub use call::controls::{Moderation, OwnMic, SelfVoice, Talk, VoiceControl};
pub use call::dm_calls::{CallMark, DmCallView, DmCalls, Unanswered, call_channel, call_minutes};
pub use call::grid::{CallGrid, CallPerson, CallViewChoices, StreamEnded};
pub use call::held::{PasswordAsk, PasswordProblem, VoiceCall};
pub use call::identity::{CallIdentity, KeyLine, Shield, ShieldKind, ShieldOpens, key_lines};
pub use call::link::CallLink;
pub use call::panel::{
    CallFailure, CallPing, CallQuality, PanelPhase, VoicePanel, format_call_timer,
};
pub use call::room_info::{RoomInfo, StreamKind};
pub use call::roster::VoiceRoster;
pub use call::stage::{CallLayout, PeoplePlace, TileKey};
pub use call::tile_pack::{PackRect, PackTile, TileSize, pack_tiles};
pub use channels::activity::{Activity, Quiet, UnreadCounts};
pub use channels::main_content::MainContent;
pub use channels::notify_levels::NotifyLevels;
pub use channels::sidebar_pins::SidebarPins;
pub use channels::tree::{
    ChannelDraft, ChannelGroup, ChannelSpot, ChannelTree, Doing, GroupKey, ModeratorAct, Silence,
    VoiceParticipant, group_channels, step_in,
};
pub use conversation::blocked_runs::Fold;
pub use conversation::composer_draft::{ComposerDrafts, Draft, DraftKey, DraftReply};
pub use conversation::emoji_catalog::{EmojiCatalog, EmojiGroup, RecentEmoji, SkinTone};
pub use conversation::pins::PinChanges;
pub use conversation::visit::{OpenAt, UnreadBar, Visit};
pub use conversation::window::{
    GROUP_THRESHOLD_MS, JumpTo, ListChange, MessageWindow, WindowRow, index_by_key,
};
pub use device_label::{DeviceLabel, device_label};
pub use direct::messages::{DirectMessages, DmEntry, title_of};
pub use direct::requests::DmRequests;
pub use direct::tabs::{DmTabs, MAX_OPEN_TABS};
pub use direct::view::{DirectTab, DmView};
pub use forums::pages::{ForumFoot, ForumPages, ForumPosts, MAX_TAG_FILTERS};
pub use forums::settings::{ForumEditor, ForumProblem, TagDraft, TagKey};
pub use forums::view::{ForumChoices, ForumLayout};
pub use media::layout::{Mosaic, Tile, is_picture};
pub use models::{
    AccumulatorSource, Applied, Audience, ENDED_COVER, InviteOutcome, OnSessionEnded, ViewModels,
    start_pump,
};
pub use navigator::{ComeBack, GonePlace, Navigator, OnConnect, Popout, Route, RouteKind};
pub use owncord_client::types::VisiblePanes;
pub use people::blocks::Blocks;
pub use people::groups::{GroupEntry, GroupKind, MemberGroup};
pub use people::members::{Member, MemberList};
pub use people::moderation::ModerationSignals;
pub use people::rights::{Right, Rights};
pub use revision::Revision;
pub use search::{
    FilterChip, HitGroup, MIN_QUERY_CHARS, Preview, SEARCH_DEBOUNCE, SEARCH_MIN_INTERVAL,
    SearchResults, SearchStatus, SearchTicket, filter_chips, hit_preview, hit_time, is_searchable,
    plain_line, remove_filter,
};
pub use servers::layout::{FoldedRow, Layout};
pub use servers::list::{ConnectionBadge, Lost, ServerEntry, ServerList, SessionEnd};
pub use servers::settings_tab::{SettingsGroup, SettingsTab};
pub use servers::tab_order::{
    FOLDER_COLORS, FolderSlot, Side, TabEdit, TabItem, TabSlot, arranged,
};
pub use time::formats::{ClockCycle, DateOrder, TimeFormats};
pub use time::server::{parse_server_time, server_date, server_time_label};
pub use time::{
    DayLabel, RelUnit, TimeLabel, local_time, log_time, now_unix, now_unix_ms, parse_rfc3339,
    relative, today, until_next_day, until_tomorrow,
};

pub use call::channel::{
    ModerationState, VoiceChannelInfo, VoiceModeration, can_drag, session_timer,
    voice_channel_info, voice_moderation,
};

/// Local date and time of a row, as the view models compute it.
pub use jiff::civil::{Date, DateTime};
/// Re-exported so the app reads time zones without naming `jiff`.
pub use jiff::tz::TimeZone;
