//! The channel routes over the server's one-seat store (api.md "PUT/DELETE
//! /api/v1/channels/{id}/nsfw-acknowledgement"), and the refusal of the
//! content of an age-restricted channel until the viewer agreed.

use std::sync::Arc;

use owncord_core::connection::BoxFuture;
use owncord_core::{ApiError, ChannelOp, ChannelsSource};
use owncord_proto::payloads::WireCategory;
use owncord_proto::{ChannelId, RestErrorCode};
use serde_json::{Value, json};

use super::{FakeServer, State, frame};

/// What the channel routes did.
#[derive(Debug, Default)]
pub(super) struct ChannelCalls {
    /// Consent changes to park after the server stored them.
    hold: bool,
    /// Consent changes so far: the channel and the choice.
    consents: Vec<(i64, bool)>,
    /// Reads refused for want of consent.
    refused: Vec<i64>,
    /// The changes asked for by a manager.
    managed: Vec<ChannelOp>,
    /// What a manager who asks for the categories gets.
    categories: Vec<Value>,
}

fn http(status: u16, code: RestErrorCode) -> ApiError {
    ApiError::Transport(owncord_transport::TransportError::Http {
        status,
        api_code: Some(code),
    })
}

impl State {
    fn channel_row(&mut self, channel: i64) -> Option<&mut Value> {
        self.channels.iter_mut().find(|c| c["id"] == channel)
    }

    /// Refuses a read of `channel` (or of a thread in it) the viewer has
    /// not agreed to view.
    pub(super) fn check_consent(&mut self, channel: i64) -> Result<(), ApiError> {
        let parent = self
            .threads
            .get(&channel)
            .and_then(|t| t["parent_id"].as_i64())
            .unwrap_or(channel);
        let closed = self
            .channel_row(parent)
            .is_some_and(|c| c["nsfw"] == true && c["nsfw_acknowledged"] != true);
        if closed {
            self.channel_calls.refused.push(channel);
            return Err(http(403, RestErrorCode::NsfwAcknowledgementRequired));
        }
        Ok(())
    }

    fn store_consent(&mut self, channel: i64, agreed: bool) -> Result<(), ApiError> {
        let row = self
            .channel_row(channel)
            .ok_or_else(|| http(404, RestErrorCode::NotFound))?;
        if row["nsfw"] != true {
            return Err(http(409, RestErrorCode::NotNsfw));
        }
        row["nsfw_acknowledged"] = json!(agreed);
        self.channel_calls.consents.push((channel, agreed));
        Ok(())
    }
}

impl FakeServer {
    /// The channel routes over the store.
    pub fn channel_routes(&self) -> Arc<dyn ChannelsSource> {
        Arc::new(FakeChannels {
            server: self.clone(),
        })
    }

    /// The consent changes the server took, in order.
    pub fn consents(&self) -> Vec<(i64, bool)> {
        self.lock().channel_calls.consents.clone()
    }

    /// The channels whose content was asked for without consent, in order.
    pub fn refused_reads(&self) -> Vec<i64> {
        self.lock().channel_calls.refused.clone()
    }

    /// The changes a manager asked for, in order. This server only notes
    /// them; the real one is tested by `owncord-realserver-tests`.
    pub fn managed(&self) -> Vec<ChannelOp> {
        self.lock().channel_calls.managed.clone()
    }

    /// The category list of the server, for a manager who asks for it.
    pub fn keep_categories(&self, names: &[&str]) {
        let rows = (1..).zip(names);
        self.lock().channel_calls.categories = rows
            .map(|(id, name)| json!({"id": id, "name": name, "position": id}))
            .collect();
    }

    /// Holds (or lets go) the answers to consent changes the server took.
    pub fn hold_consents(&self, hold: bool) {
        self.lock().channel_calls.hold = hold;
        self.touched();
    }

    /// The viewer agrees or withdraws on another device: the others hear
    /// `nsfw_ack`.
    pub fn consent_elsewhere(&self, channel: i64, agreed: bool) {
        let _ = self.lock().store_consent(channel, agreed);
        let ack = json!({"channel_id": channel, "acknowledged": agreed});
        self.inject(&frame("nsfw_ack", ack, None, None, None));
    }
}

struct FakeChannels {
    server: FakeServer,
}

impl ChannelsSource for FakeChannels {
    fn set_age_consent(
        &self,
        channel: ChannelId,
        agreed: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            server.lock().store_consent(channel.get(), agreed)?;
            loop {
                let changed = server.inner.changed.notified();
                if !server.lock().channel_calls.hold {
                    return Ok(());
                }
                changed.await;
            }
        })
    }

    fn manage(&self, op: ChannelOp) -> BoxFuture<'static, Result<(), ApiError>> {
        self.server.lock().channel_calls.managed.push(op);
        Box::pin(async { Ok(()) })
    }

    fn categories(&self) -> BoxFuture<'static, Result<Vec<WireCategory>, ApiError>> {
        let list = self.server.lock().channel_calls.categories.clone();
        let list = serde_json::from_value(json!(list)).map_err(|_| ApiError::BadReply);
        Box::pin(async { list })
    }
}
