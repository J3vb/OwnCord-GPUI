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

pub mod activity;
pub mod autocomplete;
mod blocked_runs;
pub mod blocks;
pub mod call_grid;
pub mod call_link;
pub mod calls;
pub mod channel_tree;
pub mod composer_draft;
pub mod direct;
pub mod dm_tabs;
pub mod dm_view;
pub mod embeds;
pub mod emoji_catalog;
pub mod files;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;
pub mod forum_pages;
pub mod forum_settings;
pub mod forum_view;
pub mod forward;
pub mod identity;
pub mod image_view;
pub mod invites;
pub mod layout;
pub mod main_content;
pub mod media_layout;
pub mod media_pages;
pub mod member_groups;
pub mod member_list;
mod member_search;
pub mod message_window;
pub mod moderation;
pub mod navigator;
pub mod notify_levels;
pub mod pins;
pub mod places;
mod posting;
pub mod profile;
pub mod rank;
pub mod requests;
pub mod revision;
pub mod rights;
pub mod room_info;
pub mod router;
pub mod search;
pub mod search_suggest;
pub mod server_list;
pub mod settings_tab;
pub mod sidebar_pins;
pub mod sign_ins;
pub mod source;
pub mod tab_order;
pub mod thread_pages;
pub mod threads;
pub mod tile_pack;
pub mod time;
pub mod time_formats;
mod told_times;
pub mod visit;
pub mod voice;
pub mod voice_channel;
mod voice_doing;
pub mod voice_sounds;

pub use owncord_text::slash;

pub use activity::{Activity, Quiet, UnreadCounts};
pub use blocked_runs::Fold;
pub use blocks::{Blocks, ShownAgain};
pub use call_grid::{
    CallGrid, CallLayout, CallPerson, CallViewChoices, PeoplePlace, StreamEnded, TileKey,
};
pub use call_link::CallLink;
pub use calls::{CallMark, DmCallView, DmCalls, Unanswered, call_channel, call_minutes};
pub use channel_tree::{
    ChannelDraft, ChannelGroup, ChannelSpot, ChannelTree, Doing, GroupKey, ModeratorAct, Silence,
    VoiceParticipant, group_channels, step_in,
};
pub use composer_draft::{ComposerDrafts, Draft, DraftKey, DraftReply};
pub use direct::{DirectMessages, DmEntry};
pub use dm_tabs::{DmTabs, MAX_OPEN_TABS};
pub use dm_view::DirectTab;
pub use emoji_catalog::{EmojiCatalog, EmojiGroup, RecentEmoji, SkinTone};
pub use forum_pages::{ForumFoot, ForumPages, ForumPosts, MAX_TAG_FILTERS};
pub use forum_settings::{ForumEditor, ForumProblem, TagDraft, TagKey};
pub use forum_view::{ForumChoices, ForumLayout};
pub use identity::{CallIdentity, KeyLine, Shield, ShieldKind, ShieldOpens, key_lines};
pub use layout::{FoldedRow, Layout};
pub use main_content::MainContent;
pub use media_layout::{Mosaic, Tile, is_picture};
pub use member_groups::{GroupEntry, GroupKind, MemberGroup};
pub use member_list::{Member, MemberList};
pub use message_window::{GROUP_THRESHOLD_MS, JumpTo, ListChange, MessageWindow, WindowRow};
pub use moderation::ModerationSignals;
pub use navigator::{
    ComeBack, GonePlace, Navigator, OnConnect, OnScreen, Popout, Route, RouteKind,
};
pub use notify_levels::NotifyLevels;
pub use owncord_client::types::VisiblePanes;
pub use pins::PinChanges;
pub use places::{Anchor, Places};
pub use requests::DmRequests;
pub use revision::Revision;
pub use rights::{Right, Rights};
pub use room_info::{RoomInfo, StreamKind};
pub use router::{
    Applied, Audience, ENDED_COVER, InviteOutcome, OnSessionEnded, ViewModels, start_pump,
};
pub use search::{
    FilterChip, HitGroup, MIN_QUERY_CHARS, Preview, SearchResults, SearchStatus, SearchTicket,
    StandIns, filter_chips, hit_preview, hit_time, is_searchable, one_plain_line, plain_line,
    remove_filter,
};
pub use server_list::{ConnectionBadge, Lost, ServerEntry, ServerList, SessionEnd};
pub use settings_tab::{SettingsGroup, SettingsTab};
pub use sidebar_pins::SidebarPins;
pub use sign_ins::{DeviceLabel, device_label, parse_server_time, server_date, server_time_label};
pub use source::AccumulatorSource;
pub use tab_order::{FOLDER_COLORS, FolderSlot, Side, TabEdit, TabItem, TabSlot, arranged};
pub use tile_pack::{PackRect, PackTile, TileSize, pack_tiles};
pub use time::{
    DayLabel, RelUnit, TimeLabel, local_time, log_time, now_unix, now_unix_ms, parse_rfc3339,
    relative, today, until_next_day, until_tomorrow,
};
pub use time_formats::{ClockCycle, DateOrder, TimeFormats};
pub use told_times::told_times;
pub use visit::{OpenAt, UnreadBar, Visit};
pub use voice::{
    CallExtra, CallFailure, CallPing, CallQuality, IdentityAsk, JoinBy, Moderation, OwnMic,
    PanelPhase, PasswordAsk, PasswordProblem, SelfVoice, Talk, VoiceCall, VoiceControl, VoicePanel,
    VoiceRoster, WhyOff, format_call_timer,
};
pub use voice_sounds::{CallView, VoiceSounds};

pub use voice_channel::{
    ModerationState, VoiceChannelInfo, VoiceModeration, can_drag, session_timer,
    voice_channel_info, voice_moderation,
};

/// Local date and time of a row, as the view models compute it.
pub use jiff::civil::{Date, DateTime};
/// Re-exported so the app reads time zones without naming `jiff`.
pub use jiff::tz::{TimeZone, reset_system_time_zone_cache};
