//! What the alert policy asks about a session, answered from the view models
//! and the settings.

use std::sync::Arc;

use gpui::App;
use owncord_client::notify::{AlertPrefs, AlertView, Level, PlaceInfo, RunKind};
use owncord_client::types::{
    ChannelId, HistoryEdge, MessageId, MessageKey, RoleId, SessionId, UserId, WindowKey,
};
use owncord_viewmodel::ViewModels;

use super::tokens;

/// What the policy asks of one session, answered from the view models.
pub(super) struct ModelView<'a> {
    pub(super) cx: &'a App,
    pub(super) models: &'a ViewModels,
    session: SessionId,
    me: UserId,
    key: Arc<str>,
    label: Option<String>,
    /// The session's members, whether or not it is shown.
    pub(super) members: Option<&'a owncord_viewmodel::MemberList>,
}

impl<'a> ModelView<'a> {
    /// `None` when the session is not signed in or its user is unknown (own
    /// messages could not be told apart).
    pub(super) fn new(session: SessionId, models: &'a ViewModels, cx: &'a App) -> Option<Self> {
        let servers = models.servers.read(cx);
        let entry = servers.entry(session)?;
        let me = entry.user?;
        let signed_in = servers
            .entries()
            .iter()
            .filter(|e| e.session.is_some())
            .count();
        Some(Self {
            cx,
            models,
            session,
            me,
            key: Arc::clone(&entry.key),
            label: (signed_in > 1).then(|| {
                owncord_ui::streamer::server_text(&entry.key, &entry.name, cx).to_string()
            }),
            members: models.members_of(session, cx),
        })
    }

    fn member(&self, user: UserId) -> Option<&'a owncord_viewmodel::Member> {
        self.members?.member(user)
    }

    /// Whether the call in the DM `channel` rings here.
    pub(super) fn rings(&self, channel: ChannelId) -> bool {
        let calls = self.models.calls.read(self.cx);
        calls.rings_in(self.session, channel)
    }

    /// The name of `channel` when it is a group DM.
    pub(super) fn group_name(&self, channel: ChannelId) -> Option<String> {
        let direct = self.models.direct.read(self.cx);
        let dm = direct.entry(self.session, channel)?;
        dm.row.is_group.then(|| dm.title.to_string())
    }

    fn navigator(&self) -> &'a owncord_viewmodel::Navigator {
        self.models.navigator.read(self.cx)
    }

    /// This session's navigator while nothing covers its chat: under the
    /// Settings window no conversation is open to the reader.
    fn uncovered(&self) -> Option<&'a owncord_viewmodel::Navigator> {
        let nav = self.navigator();
        (nav.session() == Some(self.session) && nav.settings().is_none()).then_some(nav)
    }

    /// Whether the loaded rows of the open conversation `channel` go up to
    /// the newest message. Scrolled up they still do, and so does one whose
    /// rows are on their way; after a jump deep into its history they do not.
    fn reaches_live_tail(&self, channel: ChannelId) -> bool {
        (self.models.open_window(WindowKey(channel)))
            .is_none_or(|w| w.read(self.cx).newer() == HistoryEdge::End)
    }
}

impl AlertView for ModelView<'_> {
    fn me(&self) -> UserId {
        self.me
    }

    fn has_role(&self, role: RoleId) -> bool {
        self.member(self.me)
            .is_some_and(|m| m.row.role_ids.contains(&role))
    }

    fn place(&self, channel: ChannelId) -> Option<PlaceInfo> {
        let name = |id| {
            let row = self.models.channel(self.session, id)?;
            Some(row.name.to_string())
        };
        if let Some(name) = name(channel) {
            return Some(PlaceInfo::Channel { name });
        }
        if let Some(dm) = self
            .models
            .direct
            .read(self.cx)
            .entry(self.session, channel)
        {
            return Some(PlaceInfo::Dm {
                name: dm.title.to_string(),
            });
        }
        let thread = self
            .models
            .threads
            .read(self.cx)
            .get(self.session, channel)?;
        Some(PlaceInfo::Thread {
            parent: thread.parent,
            parent_name: name(thread.parent)?,
            name: thread.name.to_string(),
            watching: self
                .uncovered()
                .is_some_and(|nav| nav.thread_panel() == Some(channel)),
            followed: thread.following == Some(true),
        })
    }

    fn blocked(&self, user: UserId) -> bool {
        (self.models.blocks.read(self.cx)).is_blocked(self.session, user)
    }

    fn user_name(&self, user: UserId) -> Option<String> {
        self.member(user).map(|m| m.name.to_string())
    }

    fn token_text(&self, token: &RunKind) -> Option<String> {
        tokens::text(self, token)
    }

    fn level(&self, channel: ChannelId) -> Level {
        self.models.notify_level(self.session, channel, self.cx)
    }

    fn muted(&self, channel: ChannelId) -> bool {
        self.models.muted(self.session, channel, self.cx).is_some()
    }

    fn prefs(&self) -> AlertPrefs {
        crate::follow::notifications::prefs(self.cx)
    }

    fn dnd(&self) -> bool {
        self.models.dnd(self.session, self.cx)
    }

    fn window_focused(&self) -> bool {
        self.navigator().window_focused()
    }

    fn on_a_phone(&self) -> bool {
        owncord_ui::Theme::of(self.cx).layout.touch
    }

    fn main_channel(&self) -> Option<ChannelId> {
        // Not a chat hidden beside a call, which nobody reads.
        self.uncovered()?.visible_panes().main_channel
    }

    fn main_at_live_tail(&self) -> bool {
        self.main_channel()
            .is_some_and(|c| self.reaches_live_tail(c))
    }

    fn dm_popup(&self) -> Option<(ChannelId, bool)> {
        let dm = self.uncovered()?.open_dm()?;
        Some((dm, self.reaches_live_tail(dm)))
    }

    fn watermark(&self, channel: ChannelId) -> Option<MessageId> {
        let window = self.models.open_window(WindowKey(channel))?.read(self.cx);
        if window.session() != Some(self.session) {
            return None;
        }
        window.rows().iter().rev().find_map(|r| match r.row.key {
            MessageKey::Server(id) => Some(id),
            MessageKey::Local(_) => None,
        })
    }

    fn streamer_mode(&self) -> bool {
        owncord_ui::streamer::on(self.cx)
    }

    fn server_key(&self) -> Arc<str> {
        Arc::clone(&self.key)
    }

    fn session(&self) -> SessionId {
        self.session
    }

    fn server_label(&self) -> Option<String> {
        self.label.clone()
    }
}
