//! `feat-moderation` (L5): the moderation of a server: the Moderation Center
//! (`docs/design/UI-116.md`) with the reports and appeals, the banned members,
//! the window that deletes a channel's newest messages, the window that
//! reports a message or a file, and the bar with the warnings the user got
//! and the join alarm (`docs/design/UI-119.md`).
//!
//! Never: imports another feature; decides who may do what (the server does,
//! and the screen only leaves out what it would refuse).

mod actions;
pub mod center;
pub mod member;
mod notices;
mod parts;
mod purge_dialog;
mod questions;
mod report_dialog;
mod sending;

pub use actions::{ActRights, MemberActions, ModerationActions, NoticeActions, StandingActions};
pub use center::page::CenterPage;
pub use center::{ModerationCenter, Tab};
pub use member::Member;
pub use member::ban_dialog::BanDialog;
pub use member::banned::BannedList;
pub use member::menu::{member_items, report_member, role_items};
pub use member::nickname_dialog::NicknameDialog;
pub use member::warn_dialog::WarnDialog;
pub use notices::Notices;
pub use purge_dialog::{PurgeDialog, Purged};
pub use report_dialog::ReportDialog;
