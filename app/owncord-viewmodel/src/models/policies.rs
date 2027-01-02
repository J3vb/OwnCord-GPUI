//! A server's policies: what they allow, and what follows a change of them.

use std::sync::Arc;

use gpui::App;
use owncord_client::types::{ServerPolicies, SessionId};

use super::ViewModels;

/// What shows a policy that changed, apart from what heard of it already.
pub(super) struct Moved {
    /// The rows of the sidebar.
    pub(super) rows: bool,
    /// Whether the voice rooms have a chat.
    pub(super) chat: bool,
    /// The embeds under messages.
    pub(super) cards: bool,
}

impl ViewModels {
    /// `session`'s server policies; the defaults until its `auth_ok`.
    pub fn policies(&self, session: SessionId) -> Arc<ServerPolicies> {
        self.known_policies(session).cloned().unwrap_or_default()
    }

    /// `session`'s server policies; `None` until its `auth_ok`.
    pub(super) fn known_policies(&self, session: SessionId) -> Option<&Arc<ServerPolicies>> {
        self.kept.get(&session)?.policies.as_ref()
    }

    /// The welcome message the owner of `session`'s server wrote, until the user closed it.
    pub fn welcome(&self, session: SessionId, cx: &App) -> Option<Arc<str>> {
        let text = self.known_policies(session)?.own_welcome()?.clone();
        let server = self.server_key(session, cx)?;
        let closed = self.layout.read(cx).welcome_closed(server, &text);
        (!closed).then_some(text)
    }

    /// Whether `session`'s server has threads (a message may start one).
    pub fn threads_enabled(&self, session: SessionId) -> bool {
        self.known_policies(session).is_some_and(|p| p.threads)
    }

    /// Whether `session`'s server scales big pictures. Until its policies are
    /// known it counts as one that does, so a warm start finds the previews
    /// it kept on disk.
    pub fn picture_previews(&self, session: SessionId) -> bool {
        (self.known_policies(session)).is_none_or(|p| p.upload.thumbnails)
    }

    /// Whether `session`'s server builds link cards (read per drawn row,
    /// so no allocation).
    pub fn link_cards(&self, session: SessionId) -> bool {
        self.known_policies(session).is_some_and(|p| p.link_cards)
    }

    /// Keeps the policies of `session` and tells the lists that follow them.
    pub(super) fn policies_changed(
        &mut self,
        session: SessionId,
        policies: &Arc<ServerPolicies>,
        cx: &mut App,
    ) -> Moved {
        let cards = self.link_cards(session) != policies.link_cards;
        let held = self.policies(session);
        let chat = held.voice_text_chat != policies.voice_text_chat;
        // Whether a channel takes messages follows the first two, and whether
        // it lists its threads the last.
        let rows = chat
            || held.new_member_wait_until_ms != policies.new_member_wait_until_ms
            || held.threads != policies.threads;
        // The composers follow the upload policy, the shared game and song
        // whether the server shows them, the welcome bar its text.
        let followed = held.upload != policies.upload
            || held.shows_games() != policies.shows_games()
            || held.shows_songs() != policies.shows_songs()
            || held.welcome != policies.welcome;
        let level = held.notification_default != policies.notification_default;
        self.kept.entry(session).or_default().policies = Some(Arc::clone(policies));
        if followed {
            self.servers.update(cx, |s, cx| {
                s.touch();
                cx.notify();
            });
        }
        if level {
            self.notify_levels.update(cx, |_, cx| cx.notify());
        }
        Moved { rows, chat, cards }
    }
}
