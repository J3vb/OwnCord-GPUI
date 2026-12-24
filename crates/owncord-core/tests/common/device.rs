//! One device of an account: a session of its own token on a server that
//! others use too, and what a test does with it.

use std::sync::Arc;
use std::time::Duration;

use owncord_core::actions::{ActionOutcome, MessageAction};
use owncord_core::{DeltaView, SessionCommand, new_request_id};
use owncord_proto::{ChannelId, MessageId};
use owncord_testserver::{FakeServer, MemConnector};
use secrecy::SecretString;
use tokio::sync::oneshot;

use super::{Harness, panes};

pub trait Device {
    /// Signs `user` in with `token`, with channel 1 on screen and read.
    fn start(server: &FakeServer, token: &str, user: i64) -> Self;
    /// What the screen shows now.
    fn shown(&mut self) -> &DeltaView;
    /// Opens `channel` in the main pane.
    fn show(&self, channel: ChannelId);
    /// Does `action` to a message; the answer comes on the returned end.
    fn act(
        &self,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
    ) -> oneshot::Receiver<ActionOutcome>;
    /// Waits until `f` holds, for at most two minutes.
    async fn until(&mut self, what: &str, f: impl FnMut(&mut Self) -> bool);
    /// Waits until it is connected.
    async fn connected(&mut self);
}

impl Device for Harness {
    fn start(server: &FakeServer, token: &str, user: i64) -> Self {
        let conn = MemConnector::new(server.clone());
        let mut device = Self::spawn(server.clone(), panes(), 256, |p| {
            p.token = SecretString::from(token.to_owned());
            p.connector = Arc::new(conn.clone());
            p.history = server.history_for(user);
            p.dms = server.dms_for(user);
        });
        device.conn = Some(conn);
        device
    }

    fn shown(&mut self) -> &DeltaView {
        self.pump();
        &self.view
    }

    fn show(&self, channel: ChannelId) {
        self.panes.send_modify(|p| p.main_channel = Some(channel));
    }

    fn act(
        &self,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
    ) -> oneshot::Receiver<ActionOutcome> {
        let (reply, answer) = oneshot::channel();
        let act = SessionCommand::Act {
            request: new_request_id(),
            channel,
            message,
            action,
            reply,
        };
        self.handle.command(act).unwrap();
        answer
    }

    async fn until(&mut self, what: &str, f: impl FnMut(&mut Self) -> bool) {
        self.wait(what, Duration::from_secs(120), f).await;
    }

    async fn connected(&mut self) {
        self.until("connected", |d| d.is_connected()).await;
    }
}
