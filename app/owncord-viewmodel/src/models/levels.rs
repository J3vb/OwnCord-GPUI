//! What the signed-in user may do in a channel, how much it notifies them and what
//! is unread.

use std::sync::Arc;

use gpui::{App, Entity, Subscription};
use owncord_client::notify::Level;
use owncord_client::notify_choices::{AdminLevels, Mute};
use owncord_client::types::{ChannelId, ChannelRow, SessionId};

use super::ViewModels;
use crate::channels::activity::{Quiet, UnreadCounts};
use crate::channels::notify_levels::NotifyLevels;
use crate::people::members::Member;
use crate::people::rights::Rights;

impl ViewModels {
    /// The viewer's row in the member list on screen: the truth about their
    /// status (D-265).
    pub fn own_member<'a>(&self, cx: &'a App) -> Option<&'a Member> {
        let members = self.shown_members.read(cx);
        let session = members.session()?;
        let servers = self.servers.read(cx).entries();
        let me = servers.iter().find(|e| e.session == Some(session))?.user?;
        members.members().iter().find(|m| m.user == me)
    }

    /// Channel `channel` of `session`, on screen or not.
    pub fn channel(&self, session: SessionId, channel: ChannelId) -> Option<&Arc<ChannelRow>> {
        let list = self.channels.get(&session)?;
        list.iter().find(|c| c.id == channel)
    }

    /// The notification level in force for `channel` of `session`: the
    /// user's choices, then the admin's defaults (D-232).
    pub fn notify_level(&self, session: SessionId, channel: ChannelId, cx: &App) -> Level {
        self.level_of(session, cx, |levels, key| {
            levels.level(key, channel, self.admin_levels(session, channel))
        })
    }

    /// The level `channel` of `session` follows without one of its own.
    pub fn inherited_level(&self, session: SessionId, channel: ChannelId, cx: &App) -> Level {
        self.level_of(session, cx, |levels, key| {
            levels.inherited(key, self.admin_levels(session, channel))
        })
    }

    fn admin_levels(&self, session: SessionId, channel: ChannelId) -> AdminLevels {
        AdminLevels {
            server: self
                .policies
                .get(&session)
                .map(|p| p.notification_default)
                .unwrap_or_default(),
            channel: self
                .channel(session, channel)
                .map(|c| c.notification_default)
                .unwrap_or_default(),
        }
    }

    fn level_of(
        &self,
        session: SessionId,
        cx: &App,
        ask: impl FnOnce(&NotifyLevels, &str) -> Level,
    ) -> Level {
        let levels = self.notify_levels.read(cx);
        match self.server_key(session, cx) {
            Some(key) => ask(levels, key),
            None => levels.global(),
        }
    }

    /// The mute of `channel` of `session` that holds now.
    pub fn muted(&self, session: SessionId, channel: ChannelId, cx: &App) -> Option<Mute> {
        let key = self.server_key(session, cx)?;
        self.notify_levels.read(cx).muted(key, channel)
    }

    /// `session`'s unread state as the user's mutes and levels leave it.
    pub fn unread_counts(&self, session: SessionId, cx: &App) -> UnreadCounts {
        self.activity.read(cx).counts(session, |channel| Quiet {
            muted: self.muted(session, channel, cx).is_some(),
            nothing: self.notify_level(session, channel, cx) == Level::Nothing,
        })
    }

    /// Puts [`Self::unread_counts`] on `session`'s server tab.
    pub(super) fn refresh_unread(&self, session: SessionId, cx: &mut App) {
        let counts = self.unread_counts(session, cx);
        self.servers.update(cx, |s, cx| {
            if s.set_unread(session, counts.unread, counts.mentions)
                | s.set_direct(session, counts.direct)
            {
                cx.notify();
            }
        });
    }

    /// Counts every session's unread state again whenever the user's mutes
    /// or levels change, while the subscription lives.
    pub fn follow_levels(models: &Entity<Self>, cx: &mut App) -> Subscription {
        let (levels, weak) = (models.read(cx).notify_levels.clone(), models.downgrade());
        cx.observe(&levels, move |_, cx| {
            let Some(models) = weak.upgrade() else {
                return;
            };
            models.update(cx, |m, cx| {
                let entries = m.servers.read(cx).entries();
                let sessions: Vec<_> = entries.iter().filter_map(|e| e.session).collect();
                for session in sessions {
                    m.refresh_unread(session, cx);
                }
            });
        })
    }

    /// What the signed-in user's roles allow on `session`'s server; nothing
    /// until its members and roles came.
    pub fn rights(&self, session: SessionId, cx: &App) -> Rights {
        let me = self.servers.read(cx).user(session);
        let list = self.members_of(session, cx);
        let (Some(me), Some(list)) = (me, list) else {
            return Rights::default();
        };
        let row = list.members().iter().find(|m| m.user == me);
        row.map_or(Rights::default(), |m| {
            Rights::of(list.roles(), &m.row.role_ids)
        })
    }
}
