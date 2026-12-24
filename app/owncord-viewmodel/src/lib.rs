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

pub mod call_grid;
pub mod call_link;
pub mod calls;
mod channels;
mod conversation;
pub mod direct;
pub mod dm_tabs;
pub mod dm_view;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;
pub mod forum_pages;
pub mod forum_settings;
pub mod forum_view;
pub mod identity;
pub mod invites;
pub mod layout;
mod media;
pub mod models;
pub mod navigator;
mod people;
pub mod requests;
pub mod room_info;
pub mod search;
pub mod server_list;
pub mod settings_tab;
pub mod sign_ins;
pub mod tab_order;
pub mod tile_pack;
pub mod time;
pub mod time_formats;
pub mod voice;
pub mod voice_channel;
pub mod voice_sounds;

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

pub use call_grid::{CallGrid, CallLayout, CallPerson, CallViewChoices, PeoplePlace, TileKey};
pub use call_link::CallLink;
pub use calls::{CallMark, DmCallView, DmCalls, Unanswered, call_channel, call_minutes};
pub use channels::activity::{Activity, Quiet, UnreadCounts};
pub use channels::main_content::MainContent;
pub use channels::notify_levels::NotifyLevels;
pub use channels::sidebar_pins::SidebarPins;
pub use channels::tree::{
    ChannelDraft, ChannelGroup, ChannelSpot, ChannelTree, GroupKey, ModeratorAct, Silence,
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
pub use direct::{DirectMessages, DmEntry, title_of};
pub use dm_tabs::{DmTabs, MAX_OPEN_TABS};
pub use dm_view::{DirectTab, DmView};
pub use forum_pages::{ForumFoot, ForumPages, ForumPosts, MAX_TAG_FILTERS};
pub use forum_settings::{ForumEditor, ForumProblem, TagDraft, TagKey};
pub use forum_view::{ForumChoices, ForumLayout};
pub use identity::{CallIdentity, KeyLine, Shield, ShieldKind, ShieldOpens, key_lines};
pub use layout::{FoldedRow, Layout};
pub use media::layout::{Mosaic, Tile, is_picture};
pub use models::{
    AccumulatorSource, Applied, InviteOutcome, OnSessionEnded, ViewModels, start_pump,
};
pub use navigator::{ComeBack, GonePlace, Navigator, OnConnect, Popout, Route, RouteKind};
pub use owncord_client::types::VisiblePanes;
pub use people::blocks::Blocks;
pub use people::groups::{GroupEntry, GroupKind, MemberGroup};
pub use people::members::{Member, MemberList};
pub use people::moderation::ModerationSignals;
pub use people::rights::{Right, Rights};
pub use requests::DmRequests;
pub use room_info::{RoomInfo, StreamKind};
pub use search::{
    FilterChip, HitGroup, MIN_QUERY_CHARS, Preview, SEARCH_DEBOUNCE, SEARCH_MIN_INTERVAL,
    SearchResults, SearchStatus, SearchTicket, filter_chips, hit_preview, hit_time, is_searchable,
    plain_line, remove_filter,
};
pub use server_list::{ConnectionBadge, Lost, ServerEntry, ServerList, SessionEnd};
pub use settings_tab::{SettingsGroup, SettingsTab};
pub use sign_ins::{DeviceLabel, device_label, parse_server_time, server_date, server_time_label};
pub use tab_order::{FOLDER_COLORS, FolderSlot, Side, TabEdit, TabItem, TabSlot, arranged};
pub use tile_pack::{PackRect, PackTile, TileSize, pack_tiles};
pub use time::{
    DayLabel, RelUnit, TimeLabel, local_time, log_time, now_unix, now_unix_ms, parse_rfc3339,
    relative, today, until_next_day, until_tomorrow,
};
pub use time_formats::{ClockCycle, DateOrder, TimeFormats};
pub use voice::{
    CallFailure, CallPing, CallQuality, Moderation, OwnMic, PanelPhase, PasswordAsk,
    PasswordProblem, SelfVoice, Talk, VoiceCall, VoiceControl, VoicePanel, VoiceRoster,
    format_call_timer,
};
pub use voice_sounds::{CallView, VoiceSounds};

pub use voice_channel::{
    ModerationState, VoiceChannelInfo, VoiceModeration, can_drag, session_timer,
    voice_channel_info, voice_moderation,
};

/// Local date and time of a row, as the view models compute it.
pub use jiff::civil::{Date, DateTime};
/// Re-exported so the app reads time zones without naming `jiff`.
pub use jiff::tz::TimeZone;
