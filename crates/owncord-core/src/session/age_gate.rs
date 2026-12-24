//! Age-restricted channels in the session: until the viewer agreed, such a
//! channel and its threads are not subscribed to, not read and not held
//! (the server refuses them as well).

use std::sync::Arc;

use owncord_proto::{ChannelId, RestErrorCode};
use owncord_transport::TransportError;
use tokio::sync::oneshot;

use super::{DmDone, Live, Task};
use crate::error::ApiError;
use crate::subscriptions::VisiblePanes;

/// The server answered a change of the viewer's consent.
pub(super) struct ConsentWritten {
    channel: ChannelId,
    agreed: bool,
    /// Its [`Task::consents_withdrawn`] when the call was made.
    withdrawn: u64,
    result: Result<(), ApiError>,
    reply: oneshot::Sender<Result<(), ApiError>>,
}

/// Whether the server refused a read because the viewer's consent is
/// missing.
fn wants_consent(e: &ApiError) -> bool {
    matches!(
        e,
        ApiError::Transport(TransportError::Http {
            api_code: Some(RestErrorCode::NsfwAcknowledgementRequired),
            ..
        })
    )
}

impl Task {
    /// Asks the server to keep the viewer's choice. Nothing opens before it
    /// answered.
    pub(super) fn start_age_consent(
        &mut self,
        channel: ChannelId,
        agreed: bool,
        reply: oneshot::Sender<Result<(), ApiError>>,
    ) {
        let source = Arc::clone(&self.channels_source);
        let tx = self.dm_tx.clone();
        let withdrawn = self.withdrawals(channel);
        self.aux.spawn(async move {
            let done = ConsentWritten {
                channel,
                agreed,
                withdrawn,
                result: source.set_age_consent(channel, agreed).await,
                reply,
            };
            let _ = tx.send(DmDone::ConsentWritten(Box::new(done))).await;
        });
    }

    /// How often another device withdrew the consent for `channel`.
    fn withdrawals(&self, channel: ChannelId) -> u64 {
        self.consents_withdrawn.get(&channel).copied().unwrap_or(0)
    }

    pub(super) fn finish_age_consent(&mut self, done: ConsentWritten) {
        // Another device withdrew while this one agreed. Which of the two
        // the server took last is unknown, so the channel stays closed.
        let crossed = done.agreed && done.withdrawn != self.withdrawals(done.channel);
        let result = match done.result {
            Ok(()) if crossed => Err(ApiError::Unavailable),
            r => r,
        };
        if result.is_ok() {
            let d = self.domain.apply_nsfw_ack(done.channel, done.agreed);
            self.emit(d);
        }
        let _ = done.reply.send(result);
    }

    /// Reading `channel` (or a thread) failed with `e`: when the server
    /// wants consent the session thought it had, the channel closes.
    pub(super) fn note_consent_refusal(&mut self, channel: ChannelId, e: &ApiError) {
        if wants_consent(e) {
            let channel = self.domain.channel_of(channel);
            let d = self.domain.apply_nsfw_ack(channel, false);
            self.emit(d);
        }
    }

    /// `panes` without the ones the viewer has not agreed to view, and without
    /// what was taken away: the server ended that subscription.
    pub(super) fn agreed_panes(&self, mut panes: VisiblePanes) -> VisiblePanes {
        let gone = |c| self.domain.age_gated(c) || self.domain.is_gone(c);
        let closed = |c: Option<ChannelId>| c.is_some_and(gone);
        if closed(panes.main_channel) {
            panes.main_channel = None;
            panes.main_at_bottom = false;
        }
        if closed(panes.thread) {
            panes.thread = None;
            panes.thread_at_bottom = false;
        }
        panes
    }

    /// Follows a consent given or withdrawn, a label set or removed, and a
    /// channel that went or came back, for what is on screen. Runs before
    /// every wait of the session.
    pub(super) fn follow_access(&mut self, live: Option<&Live>) {
        let d = self.domain.unload_age_gated();
        self.emit(d);
        let shown = self.shown_panes;
        if shown.session_id.is_some_and(|s| s != self.id) {
            // Another server is on screen: this one only keeps subscriptions.
            let kept = self.subs.panes();
            let agreed = self.agreed_panes(kept);
            if agreed != kept {
                for a in self.subs.update(agreed, live.is_some()) {
                    self.sub_action(a, live);
                }
                self.read_nothing();
            }
        } else if self.agreed_panes(shown) != self.subs.panes() {
            self.apply_panes(shown, live);
        }
    }
}
