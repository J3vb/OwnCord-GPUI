//! What the moderation of a server asks of the app, one trait per part.

use std::sync::Arc;

use gpui::App;
use owncord_client::member_actions::MemberApi;
use owncord_client::moderation::ModerationApi;
use owncord_client::standing::StandingApi;
use owncord_client::types::SessionId;

/// What the user's own side of moderation asks of the app.
pub trait StandingActions: 'static {
    /// The calls about the user's own standing on `session`; `None` when it
    /// is not signed in.
    fn standing(&self, session: SessionId, cx: &mut App) -> Option<Arc<dyn StandingApi>>;
}

/// What the Moderation Center asks of the app.
pub trait ModerationActions: 'static {
    /// The moderation calls of `session`; `None` when it is not signed in.
    fn api(&self, session: SessionId, cx: &mut App) -> Option<Arc<dyn ModerationApi>>;

    /// The user's rights on `session` that decide which actions show.
    fn rights(&self, session: SessionId, cx: &App) -> ActRights;
}

/// What acting on a member asks of the app. Reporting them is in the same
/// menu.
pub trait MemberActions: StandingActions {
    /// The calls of `session`; `None` when it is not signed in.
    fn members(&self, session: SessionId, cx: &mut App) -> Option<Arc<dyn MemberApi>>;
}

/// What the bar asks of the app.
pub trait NoticeActions: MemberActions {
    /// Whether the user may refuse new accounts on `session`.
    fn may_lock_down(&self, session: SessionId, cx: &App) -> bool;

    /// Opens the server's own page with its newest members.
    fn review_members(&self, session: SessionId, cx: &mut App);
}

/// The user's rights that decide which actions are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ActRights {
    /// Delete messages of others.
    pub remove: bool,
    /// Sign members out.
    pub kick: bool,
    /// Ban members.
    pub ban: bool,
}
