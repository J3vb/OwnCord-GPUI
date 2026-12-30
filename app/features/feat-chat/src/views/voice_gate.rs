//! Why a click on a voice channel joins nothing now: no connection, a
//! timeout, or the new-member wait. The row is dimmed and says it on hover, a
//! click says it in a toast; the last two stand under the row too.
//!
//! After J3vb/OwnCord `Client/src/features/channels/voiceRowModel.ts`
//! (`voiceChannelChrome`, AGPL-3.0).

use gpui::{App, Context};
use owncord_client::types::{ChannelId, PostingLock, SessionId};
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::{ConnectionBadge, ViewModels, now_unix_ms};

use super::posting::moment;
use super::shell::ServerShell;

/// Why the user cannot join voice channel `channel` now, or `None`. Nothing
/// keeps them from the call they are in.
pub(super) fn join_lock(
    m: &ViewModels,
    session: SessionId,
    channel: ChannelId,
    cx: &App,
) -> Option<Text> {
    if m.voice.read(cx).place() == Some((session, channel)) {
        return None;
    }
    let badge = m.servers.read(cx).entry(session).map(|e| e.badge);
    match badge.unwrap_or_default() {
        ConnectionBadge::Connected => {}
        ConnectionBadge::Connecting | ConnectionBadge::Reconnecting => {
            return Some(Text::new(Key::Reconnecting));
        }
        _ => return Some(Text::new(Key::VoiceNotConnected)),
    }
    restriction(m, session, channel, cx)
}

/// The timeout or the new-member wait that keeps the user out of `channel`.
pub(super) fn restriction(
    m: &ViewModels,
    session: SessionId,
    channel: ChannelId,
    cx: &App,
) -> Option<Text> {
    if m.voice.read(cx).place() == Some((session, channel)) {
        return None;
    }
    let (key, until_ms) = match m.joining_lock(session, now_unix_ms(), cx)? {
        PostingLock::TimedOut { until_ms } => (Key::VoiceTimedOutUntil, until_ms),
        PostingLock::NewMember { until_ms } => (Key::VoiceNewMemberUntil, until_ms),
        _ => return None,
    };
    Some(Text::new(key).arg("time", moment(m, until_ms, cx)))
}

impl ServerShell {
    /// Says why `channel` cannot be joined now; false when it can.
    pub(super) fn refuse_join(
        &self,
        session: SessionId,
        channel: ChannelId,
        cx: &mut Context<Self>,
    ) -> bool {
        let why = join_lock(self.models.read(cx), session, channel, cx);
        if let Some(why) = why.clone() {
            Toast::new(ToastKind::Info, why).show(cx);
        }
        why.is_some()
    }
}
