//! One desktop client as a scenario drives it, and what its UI would show.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use owncord_client::member_actions::MemberApi;
use owncord_client::moderation::{Moderation, ModerationApi};
use owncord_client::standing::StandingApi;
use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams};
use owncord_core::{
    ConnectionState, DeltaGroup, DeltaView, MessageRow, RowState, SessionHandle, WindowKey,
};
use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_transport::Transport;
use owncord_voice_api::{
    CallOwnership, FakeVoiceEngine, VoiceDirective, output_channel, test_security,
};
use secrecy::SecretString;
use serde_json::Value;
use tokio::time::Instant;

use super::settled::{Seat, panes};
use super::{WAIT, until};

/// One desktop client: its own `Client`, fake voice engine and the
/// reference view of what its UI would show.
pub struct Device {
    pub name: &'static str,
    pub client: Client,
    pub engine: Arc<FakeVoiceEngine>,
    pub view: DeltaView,
    pub groups: Vec<DeltaGroup>,
    pub sid: Option<SessionId>,
    pub(super) seat: Option<Seat>,
}

impl Device {
    /// A client with default timings.
    pub fn new(name: &'static str) -> Self {
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine.clone(), rx, ClientTimings::default(), || {}).unwrap();
        Self {
            name,
            client,
            engine,
            view: DeltaView::default(),
            groups: Vec::new(),
            sid: None,
            seat: None,
        }
    }

    pub fn h(&self) -> ClientHandle {
        self.client.handle()
    }

    pub fn sid(&self) -> SessionId {
        self.sid.unwrap()
    }

    pub fn session(&self) -> SessionHandle {
        self.h().session(self.sid()).unwrap()
    }

    /// What the user does as a moderator. Each of the three hides the others:
    /// two of them have a `report` and an `appeal`.
    pub fn mods(&self) -> impl ModerationApi + use<> {
        self.moderation()
    }

    /// What the user does to a member as a moderator.
    pub fn members(&self) -> impl MemberApi + use<> {
        self.moderation()
    }

    /// What the user sees and says about their own account.
    pub fn own(&self) -> impl StandingApi + use<> {
        self.moderation()
    }

    fn moderation(&self) -> Moderation {
        self.h().moderation(self.sid()).unwrap()
    }

    /// Connects over `t` with `token`, shows `channel` in the main pane and
    /// waits until connected.
    pub async fn connect(&mut self, t: Arc<Transport>, token: SecretString, channel: ChannelId) {
        self.open(t, token, channel, true).await;
    }

    /// [`Device::connect`] in a window that may be in the background.
    pub(super) async fn open(
        &mut self,
        t: Arc<Transport>,
        token: SecretString,
        channel: ChannelId,
        focused: bool,
    ) {
        let h = self.h();
        let me: Value =
            serde_json::from_slice(&t.get("/api/v1/auth/me", Some(&token), None).await.unwrap())
                .unwrap();
        self.seat = Some(Seat {
            t: t.clone(),
            username: me["username"].as_str().unwrap().to_owned(),
            channel,
        });
        let me = UserId::new(me["id"].as_i64().unwrap()).unwrap();
        let profile = format!("{}/{}", t.addr().key(), self.name);
        let sid = h
            .connect(ConnectParams::over_transport(profile, t, token))
            .await
            .unwrap();
        self.sid = Some(sid);
        h.set_voice_security(sid, test_security(me)).unwrap();
        h.navigate(panes(self, channel, focused));
        self.wait_connected().await;
    }

    pub fn state(&self) -> ConnectionState {
        self.h()
            .connection_state(self.sid())
            .unwrap()
            .borrow()
            .clone()
    }

    pub fn connected(&self) -> bool {
        matches!(self.state(), ConnectionState::Connected { .. })
    }

    pub async fn wait_connected(&self) {
        let st = self.h().connection_state(self.sid()).unwrap();
        let name = self.name;
        until(&format!("{name} connected"), || {
            let s = st.borrow().clone();
            assert!(
                !matches!(s, ConnectionState::Terminal(_) | ConnectionState::Paused(_)),
                "{name}: {s:?}"
            );
            matches!(s, ConnectionState::Connected { .. })
        })
        .await;
    }

    /// Applies every pending delta group to the view.
    pub fn pump(&mut self) {
        let groups = self.h().deltas().take_all();
        self.view.apply_all(groups.iter());
        self.groups.extend(groups);
    }

    /// The rows of a channel's window.
    pub fn rows(&mut self, channel: ChannelId) -> Vec<Arc<MessageRow>> {
        self.pump();
        self.view
            .windows
            .get(&WindowKey(channel))
            .cloned()
            .unwrap_or_default()
    }

    /// The server ids of a channel's delivered rows.
    pub fn ids(&mut self, channel: ChannelId) -> Vec<i64> {
        self.pump();
        self.view.server_ids(WindowKey(channel))
    }

    /// The rows whose text is `content`.
    pub fn with_content(&mut self, channel: ChannelId, content: &str) -> Vec<Arc<MessageRow>> {
        self.rows(channel)
            .into_iter()
            .filter(|r| &*r.content == content)
            .collect()
    }

    /// Waits until a delivered row with `content` is in the window.
    pub async fn wait_delivered(&mut self, channel: ChannelId, content: &str) {
        let end = Instant::now() + WAIT;
        loop {
            if self
                .with_content(channel, content)
                .iter()
                .any(|r| r.state == RowState::Delivered && r.server_id().is_some())
            {
                return;
            }
            assert!(
                Instant::now() < end,
                "{}: timed out waiting for {content:?}",
                self.name
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Sends a message and waits until the outbox accepted it.
    pub async fn send(&self, channel: ChannelId, content: &str) -> owncord_proto::ClientMessageId {
        let ticket = self
            .h()
            .send_message(self.sid(), channel, content.to_owned())
            .unwrap();
        ticket.result.await.unwrap().unwrap()
    }

    pub fn ownership(&self) -> CallOwnership {
        self.h().ownership(self.sid())
    }

    /// `Connect` directives the engine received.
    pub fn engine_connects(&self) -> usize {
        self.engine
            .directives()
            .iter()
            .filter(|d| matches!(d, VoiceDirective::Connect { .. }))
            .count()
    }

    /// No frame failed typed decode and no frame type was unknown: the
    /// client and the server agree on the protocol for everything seen.
    pub fn assert_protocol_clean(&self) {
        let c = self.session();
        let c = c.counters();
        assert_eq!(
            c.decode_failures.load(Ordering::Relaxed),
            0,
            "{}: frames failed typed decode",
            self.name
        );
        assert_eq!(
            c.unknown_types.load(Ordering::Relaxed),
            0,
            "{}: frames of an unknown type",
            self.name
        );
    }

    /// Ends the device. If it is still connected, it has to show what a fresh
    /// sign-in shows.
    pub async fn shutdown(mut self) {
        self.shows_what_a_fresh_sign_in_shows().await;
        self.stop().await;
    }

    pub(super) async fn stop(self) {
        let report = self.h().shutdown().await;
        assert!(!report.aborted, "{}: shutdown aborted tasks", self.name);
    }
}
