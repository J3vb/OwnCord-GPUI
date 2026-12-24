//! How much a channel notifies the signed-in user, and what is unread.

use std::sync::Arc;

use gpui::{App, Entity, Subscription};
use owncord_client::notify::Level;
use owncord_client::notify_choices::{AdminLevels, Mute};
use owncord_client::types::{ChannelId, ChannelKind, ChannelRow, SessionId};

use super::ViewModels;
use crate::channels::activity::{Quiet, UnreadCounts};
use crate::channels::notify_levels::NotifyLevels;

impl ViewModels {
    /// Channel `channel` of `session`, on screen or not.
    pub fn channel(&self, session: SessionId, channel: ChannelId) -> Option<&Arc<ChannelRow>> {
        let kept = self.kept.get(&session)?;
        kept.channels.iter().find(|c| c.id == channel)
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
                .known_policies(session)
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

    /// Whether the user is on Do Not Disturb at `session`, by what the
    /// session itself says: the member list may be another session's, or
    /// hold a few rows only.
    pub fn dnd(&self, session: SessionId, cx: &App) -> bool {
        self.calls.read(cx).of(session).is_some_and(|c| c.dnd)
    }

    /// `session`'s unread state as its rows and the user's mutes and levels
    /// leave it.
    pub fn unread_counts(&self, session: SessionId, cx: &App) -> UnreadCounts {
        self.activity.read(cx).counts(session, |channel| Quiet {
            muted: self.muted(session, channel, cx).is_some(),
            nothing: self.notify_level(session, channel, cx) == Level::Nothing,
            voice: (self.channel(session, channel)).is_some_and(|c| c.kind == ChannelKind::Voice),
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
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use owncord_client::types::CallsView;

    use super::*;
    use crate::fixtures;

    #[gpui::test]
    fn do_not_disturb_is_one_servers(cx: &mut TestAppContext) {
        let [a, b] = [1, 2].map(|n| SessionId::new(n).unwrap());
        cx.update(|cx| {
            let models = fixtures::models(cx);
            assert!(!models.read(cx).dnd(a, cx), "nothing known");
            let view = |dnd| CallsView {
                dnd,
                ..CallsView::default()
            };
            fixtures::set_calls(&models, a, view(true), cx);
            fixtures::set_calls(&models, b, view(false), cx);
            let m = models.read(cx);
            assert!(m.dnd(a, cx) && !m.dnd(b, cx));
        });
    }
}
