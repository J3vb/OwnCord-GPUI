//! The names a post list shows, looked up once per change of the members.

use std::collections::HashMap;

use gpui::{App, Entity, Hsla, SharedString};
use owncord_client::types::{ChannelId, RoleId, UserId};
use owncord_ui::{Resolve, TimestampStyle, timestamp_text};
use owncord_viewmodel::{Revision, ViewModels, now_unix};

/// The members' and roles' names of the server on screen.
#[derive(Debug, Default)]
pub(crate) struct Names {
    /// The members they were taken from.
    pub(crate) rev: Revision,
    users: HashMap<UserId, SharedString>,
    roles: HashMap<RoleId, SharedString>,
}

impl Names {
    pub(crate) fn of(m: &ViewModels, cx: &App) -> Self {
        let members = m.shown_members().read(cx);
        Self {
            rev: members.rows_rev(),
            users: (members.members().iter())
                .map(|p| (p.user, p.name.to_string().into()))
                .collect(),
            roles: (members.roles().iter())
                .map(|r| (r.id, r.name.to_string().into()))
                .collect(),
        }
    }

    pub(crate) fn user(&self, id: UserId) -> Option<&SharedString> {
        self.users.get(&id)
    }
}

/// Resolves what the line under a title refers to.
pub(crate) struct LineResolve<'a> {
    pub(crate) names: &'a Names,
    pub(crate) models: &'a Entity<ViewModels>,
    pub(crate) cx: &'a App,
}

impl Resolve for LineResolve<'_> {
    fn user(&self, id: UserId) -> Option<SharedString> {
        self.names.user(id).cloned()
    }

    // The words as they were typed: the server sends no mention list here.
    fn user_by_name(&self, _: &str, _: &[UserId]) -> Option<(UserId, SharedString)> {
        None
    }

    fn is_me(&self, _: UserId) -> bool {
        false
    }

    fn role(&self, id: RoleId) -> Option<(SharedString, Option<Hsla>)> {
        self.names.roles.get(&id).map(|name| (name.clone(), None))
    }

    fn holds_role(&self, _: RoleId) -> bool {
        false
    }

    fn channel_by_name(&self, _: &str) -> Option<ChannelId> {
        None
    }

    fn channel_label(&self, id: ChannelId) -> Option<SharedString> {
        let tree = self.models.read(self.cx).shown_tree().read(self.cx);
        tree.channel(id).map(|c| format!("#{}", c.name).into())
    }

    fn streaming(&self) -> bool {
        owncord_ui::streamer::on(self.cx)
    }

    fn timestamp(&self, unix: i64, style: TimestampStyle) -> SharedString {
        let m = self.models.read(self.cx);
        timestamp_text(unix, style, m.tz(), m.times.read(self.cx), now_unix())
    }
}
