//! What the alert policy asks about a session, answered from the view models
//! and the settings.

use std::sync::Arc;

use gpui::App;
use owncord_client::notify::{AlertPrefs, AlertView, Level, PlaceInfo};
use owncord_client::types::{
    ChannelId, MessageId, MessageKey, RoleId, SessionId, UserId, WindowKey,
};
use owncord_viewmodel::{ViewModels, title_of};

/// What the policy asks of one session, answered from the view models.
pub(super) struct ModelView<'a> {
    cx: &'a App,
    models: &'a ViewModels,
    session: SessionId,
    me: UserId,
    key: Arc<str>,
    label: Option<String>,
    /// The session's members, whether or not it is shown.
    members: Option<&'a owncord_viewmodel::MemberList>,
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
            label: (signed_in > 1).then(|| entry.name.to_string()),
            members: models.members_of(session, cx),
        })
    }

    fn member(&self, user: UserId) -> Option<&'a owncord_viewmodel::Member> {
        self.members?.members().iter().find(|m| m.user == user)
    }

    /// Whether the call in the DM `channel` rings here.
    pub(super) fn rings(&self, channel: ChannelId) -> bool {
        let calls = self.models.calls.read(self.cx);
        (calls.of(self.session).and_then(|c| c.incoming.as_ref()))
            .is_some_and(|c| c.channel == channel)
    }

    /// The name of `channel` when it is a group DM.
    pub(super) fn group_name(&self, channel: ChannelId) -> Option<String> {
        let direct = self.models.direct.read(self.cx);
        let dm = direct.entry(self.session, channel)?;
        dm.row.is_group.then(|| title_of(&dm.row).to_string())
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
                name: title_of(&dm.row).to_string(),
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
        })
    }

    fn blocked(&self, user: UserId) -> bool {
        (self.models.blocks.read(self.cx)).is_blocked(self.session, user)
    }

    fn user_name(&self, user: UserId) -> Option<String> {
        self.member(user).map(|m| m.name.to_string())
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
        crate::alerts::sounds::dnd_at(self.models, self.session, self.cx)
    }

    fn window_focused(&self) -> bool {
        self.navigator().window_focused()
    }

    fn main_channel(&self) -> Option<ChannelId> {
        // Not a chat hidden beside a call, which nobody reads.
        self.uncovered()?.visible_panes().main_channel
    }

    fn main_at_live_tail(&self) -> bool {
        self.navigator().main_at_bottom()
    }

    fn dm_popup(&self) -> Option<(ChannelId, bool)> {
        let nav = self.uncovered()?;
        Some((nav.open_dm()?, nav.dm_at_bottom()))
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
