//! What one server has: policies, emoji, stickers, invites, direct messages, and
//! leaving or closing it.

use std::sync::Arc;

use gpui::{App, Entity};
use owncord_client::platform::deep_link::InviteInput;
use owncord_client::platform::server_key_for;
use owncord_client::types::{ChannelId, EmojiRow, ServerPolicies, SessionId, StickerRow};

use super::{InviteOutcome, ViewModels};
use crate::navigator::OnConnect;

impl ViewModels {
    /// `session`'s server policies; the defaults until its `auth_ok`.
    pub fn policies(&self, session: SessionId) -> Arc<ServerPolicies> {
        self.policies.get(&session).cloned().unwrap_or_default()
    }

    /// The welcome message of `session`'s server, until the user closed it.
    pub fn welcome(&self, session: SessionId, cx: &App) -> Option<Arc<str>> {
        let text = self.policies.get(&session)?.welcome.clone()?;
        let server = self.server_key(session, cx)?;
        let closed = self.layout.read(cx).welcome_closed(server, &text);
        (!closed).then_some(text)
    }

    /// The server key of `session`: what saved choices are kept under.
    pub fn server_key<'a>(&self, session: SessionId, cx: &'a App) -> Option<&'a Arc<str>> {
        self.servers.read(cx).entry(session).map(|e| &e.key)
    }

    /// Whether `session`'s server has threads (a message may start one).
    pub fn threads_enabled(&self, session: SessionId) -> bool {
        self.policies.get(&session).is_some_and(|p| p.threads)
    }

    /// Whether `session`'s server scales big pictures. Until its policies are
    /// known it counts as one that does, so a warm start finds the previews
    /// it kept on disk.
    pub fn picture_previews(&self, session: SessionId) -> bool {
        (self.policies.get(&session)).is_none_or(|p| p.upload.thumbnails)
    }

    /// Whether `session`'s server builds link cards (read per drawn row,
    /// so no allocation).
    pub fn link_cards(&self, session: SessionId) -> bool {
        self.policies.get(&session).is_some_and(|p| p.link_cards)
    }

    /// The custom emoji of `session`'s server; empty until they are read.
    pub fn emoji(&self, session: SessionId) -> &[Arc<EmojiRow>] {
        self.emoji.get(&session).map_or(&[], |e| &**e)
    }

    /// The stickers of `session`'s server, by name; the server list tells
    /// when they change.
    pub fn stickers(&self, session: SessionId) -> &[Arc<StickerRow>] {
        self.stickers.get(&session).map_or(&[], |s| &**s)
    }

    /// Whether the server's own emoji are known: before, a `:shortcode:`
    /// may be one of them.
    pub fn emoji_known(&self, session: SessionId) -> bool {
        self.emoji.contains_key(&session)
    }

    /// `text` as it is sent to `session`: typed `:joy:` shortcodes become
    /// their emoji in the chosen skin tone, except the server's own, which are sent as typed.
    pub fn with_emoji(&self, session: SessionId, text: &str, cx: &App) -> String {
        if !self.emoji_known(session) {
            return text.to_owned();
        }
        let own = self.emoji(session);
        let catalog = crate::EmojiCatalog::get();
        let tone = self.recent_emoji.read(cx).tone();
        owncord_text::shortcodes::replace_shortcodes(text, |name| {
            if own.iter().any(|e| *e.shortcode == *name) {
                return None;
            }
            catalog.by_name(name).map(|ch| tone.apply(ch))
        })
    }

    /// Takes an invite from a link: shows its server when the user is signed
    /// in there, else the sign-in screen. Nobody is signed out for it.
    pub fn open_invite(this: &Entity<Self>, invite: InviteInput, cx: &mut App) -> InviteOutcome {
        let m = this.read(cx);
        let session = invite
            .host
            .as_ref()
            .and_then(server_key_for)
            .and_then(|key| m.session_of(key.as_str(), cx));
        let navigator = m.navigator.clone();
        navigator.update(cx, |n, cx| {
            match session {
                Some(session) => {
                    n.open_server(session);
                }
                None => n.go_to_connect(OnConnect::Invite(invite)),
            }
            cx.notify();
        });
        if session.is_some() {
            InviteOutcome::AlreadyIn
        } else {
            InviteOutcome::Asked
        }
    }

    /// The user leaves `session`: its tab goes now. Ending it takes seconds
    /// when the server does not answer, and what is left goes with its
    /// barrier. A session the user is to come back from keeps its page until
    /// then.
    pub fn leave_server(&self, session: SessionId, cx: &mut App) {
        if !self.navigator.read(cx).comes_back_after(session) {
            self.close_tab(session, cx);
        }
    }

    pub(super) fn close_tab(&self, session: SessionId, cx: &mut App) {
        self.servers.update(cx, |s, cx| {
            if s.session_ended(session) {
                cx.notify();
            }
        });
        let next = self.servers.read(cx).active().and_then(|e| e.session);
        self.navigator.update(cx, |n, cx| {
            let was_shown = n.session() == Some(session);
            let mut changed = n.session_ended(session);
            // Another server is still open: on with that one, unless the
            // user is on the way back to this one.
            if let Some(next) = next.filter(|_| was_shown && !n.is_wanted_on_connect()) {
                changed |= n.open_server(next);
            }
            if changed {
                cx.notify();
            }
        });
    }

    /// Checks `session`'s DM list against its tabs: a DM whose unread or
    /// mentions rose gets its tab back, a DM that left loses it.
    pub(super) fn observe_dms(&mut self, session: SessionId, cx: &mut App) {
        let activity = self.activity.read(cx);
        let list: Vec<(ChannelId, u32)> = self
            .direct
            .read(cx)
            .entries(session)
            .iter()
            .map(|e| {
                let (unread, mentions) = activity.unread(session, e.id());
                (e.id(), unread.saturating_add(mentions))
            })
            .collect();
        self.navigator.update(cx, |n, cx| {
            if n.observe_dms(session, &list) {
                cx.notify();
            }
        });
    }
}
