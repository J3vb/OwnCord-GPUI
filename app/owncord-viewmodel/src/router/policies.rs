//! What follows a change of a server's policies.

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
        // The composers follow the upload policy, the shared game whether the
        // server shows one, the welcome bar its text.
        let followed = held.upload != policies.upload
            || held.shows_games() != policies.shows_games()
            || held.welcome != policies.welcome;
        let level = held.notification_default != policies.notification_default;
        self.policies.insert(session, Arc::clone(policies));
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
