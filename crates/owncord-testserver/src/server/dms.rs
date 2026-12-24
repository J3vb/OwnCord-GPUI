//! Direct messages: the open DMs the server holds, and the DM routes over
//! them and over the groups.

use std::sync::Arc;

use owncord_core::connection::BoxFuture;
use owncord_core::{ApiError, DmSource};
use owncord_proto::payloads::{DmList, DmSummary, OpenDmReply};
use owncord_proto::{ChannelId, UserId};
use serde_json::{Value, json};

use super::groups::{Refusal, refusal};
use super::{FakeServer, State, frame, rows};

impl FakeServer {
    /// Adds an open 1:1 DM with `user` (in the next `ready` and `GET /dms`);
    /// returns its channel id. Not announced: see [`FakeServer::announce_dm`].
    pub fn add_dm(&self, user: i64, unread: u32) -> i64 {
        let mut st = self.lock();
        let id = st.next_dm;
        st.next_dm += 1;
        st.dms.insert(id, dm_summary(id, user, unread));
        id
    }

    /// Answers the next `times` DM list reads with a 503.
    pub fn fail_dm_list(&self, times: u32) {
        self.lock().dm_list_failures = times;
    }

    /// Forgets a held DM without telling anyone (closed on another device
    /// while this one was away).
    pub fn drop_dm(&self, channel: i64) {
        self.lock().dms.remove(&channel);
    }

    /// Sends `dm_channel_open` for a held DM to every authenticated
    /// connection (unsequenced, as the server does).
    pub fn announce_dm(&self, channel: i64) {
        let summary = self.lock().dms.get(&channel).cloned();
        if let Some(s) = summary {
            self.inject(&frame("dm_channel_open", s, None, None, None));
        }
    }

    /// Another user posts in a DM: every authenticated connection gets it,
    /// whatever it focuses (DM events reach participants). Returns the id.
    pub fn post_dm(&self, channel: i64, author: i64, text: &str) -> i64 {
        let mut st = self.lock();
        let id = st.next_msg;
        st.next_msg += 1;
        let msg = rows::message(id, channel, author, &format!("user{author}"), text);
        st.messages
            .entry(channel)
            .or_default()
            .insert(id, msg.clone());
        if let Some(dm) = st.dms.get_mut(&channel) {
            dm["last_message_id"] = json!(id);
            dm["last_message"] = json!(text);
            dm["last_message_at"] = json!(rows::WRITTEN);
        }
        st.broadcast("chat_message", msg, None);
        drop(st);
        self.touched();
        id
    }

    /// The DM routes, served from the held summaries.
    pub fn dms(&self) -> Arc<dyn DmSource> {
        Arc::new(FakeDms {
            server: self.clone(),
            viewer: None,
        })
    }
}

pub(super) fn dm_summary(channel: i64, user: i64, unread: u32) -> Value {
    let peer = rows::dm_user(user);
    json!({
        "channel_id": channel, "name": "", "is_group": false, "icon": "",
        "recipient": peer.clone(), "recipients": [peer],
        "last_message_id": null, "last_message": "", "last_message_at": "",
        "unread_count": unread, "mention_count": 0
    })
}

/// The DM routes; `viewer` is the user who calls them (`None`: the shared
/// one-viewer seat of [`FakeServer::dms`], with no group routes).
#[derive(Clone)]
pub(super) struct FakeDms {
    pub(super) server: FakeServer,
    pub(super) viewer: Option<i64>,
}

impl super::FakeDms {
    fn viewer(&self) -> Result<i64, ApiError> {
        self.viewer.ok_or(ApiError::Unavailable)
    }

    fn run<T>(&self, f: impl FnOnce(&mut State, i64) -> Result<T, Refusal>) -> Result<T, ApiError> {
        let viewer = self.viewer()?;
        let out = f(&mut self.server.lock(), viewer);
        self.server.touched();
        out.map_err(|(status, code)| refusal(status, code))
    }
}

impl DmSource for super::FakeDms {
    fn list(&self) -> BoxFuture<'static, Result<DmList, ApiError>> {
        let server = self.server.clone();
        let viewer = self.viewer;
        Box::pin(async move {
            let list: Vec<Value> = {
                let mut st = server.lock();
                if st.dm_list_failures > 0 {
                    st.dm_list_failures -= 1;
                    return Err(ApiError::Transport(
                        owncord_transport::TransportError::Http {
                            status: 503,
                            api_code: None,
                        },
                    ));
                }
                let mut all: Vec<Value> = st
                    .dms
                    .values()
                    .rev()
                    .cloned()
                    .map(rows::listed_dm)
                    .collect();
                if let Some(v) = viewer {
                    all.extend(st.group_summaries(v));
                }
                all
            };
            server.reply("GET dms", json!({ "dm_channels": list }))
        })
    }

    /// Reopens the DM with `user`, or creates one; like the server, the
    /// caller gets no frame either way.
    fn open(&self, user: UserId) -> BoxFuture<'static, Result<OpenDmReply, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let mut st = server.lock();
            let held = st
                .dms
                .iter()
                .find(|(_, v)| v["recipient"]["id"] == json!(user.get()))
                .map(|(c, _)| *c);
            let (channel, created) = match held {
                Some(c) => (c, false),
                None => {
                    let c = st.next_dm;
                    st.next_dm += 1;
                    st.dms.insert(c, super::dm_summary(c, user.get(), 0));
                    (c, true)
                }
            };
            drop(st);
            let recipient = rows::dm_user(user.get());
            server.reply(
                "POST dms",
                json!({"channel_id": channel, "created": created, "recipient": recipient}),
            )
        })
    }

    /// Closes a 1:1 DM and confirms with `dm_channel_close`; leaves a
    /// group the viewer is in.
    fn close(&self, channel: ChannelId) -> BoxFuture<'static, Result<(), ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let in_group = this
                .viewer
                .is_some_and(|_| this.server.lock().groups.contains_key(&channel.get()));
            if in_group {
                return this.run(|st, v| st.leave_group(v, channel.get()));
            }
            let had = this.server.lock().dms.remove(&channel.get()).is_some();
            if !had {
                return Err(ApiError::BadReply);
            }
            this.server.inject(&frame(
                "dm_channel_close",
                json!({ "channel_id": channel.get() }),
                None,
                None,
                None,
            ));
            Ok(())
        })
    }

    fn create_group(
        &self,
        recipients: Vec<UserId>,
        name: String,
    ) -> BoxFuture<'static, Result<DmSummary, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let ids: Vec<i64> = recipients.iter().map(|u| u.get()).collect();
            let s = this.run(|st, v| st.create_group(v, &ids, &name))?;
            this.server.reply("POST dms/group", s)
        })
    }

    fn rename_group(
        &self,
        channel: ChannelId,
        name: String,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let s = this.run(|st, v| st.rename_group(v, channel.get(), &name))?;
            this.server.settle(s).await
        })
    }

    fn add_members(
        &self,
        channel: ChannelId,
        users: Vec<UserId>,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let ids: Vec<i64> = users.iter().map(|u| u.get()).collect();
            let s = this.run(|st, v| st.add_group_members(v, channel.get(), &ids))?;
            this.server.settle(s).await
        })
    }

    fn remove_member(
        &self,
        channel: ChannelId,
        user: UserId,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        let this = self.clone();
        Box::pin(
            async move { this.run(|st, v| st.remove_group_member(v, channel.get(), user.get())) },
        )
    }

    fn transfer_owner(
        &self,
        channel: ChannelId,
        user: UserId,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let s = this.run(|st, v| st.transfer_group_owner(v, channel.get(), user.get()))?;
            this.server.settle(s).await
        })
    }

    fn list_requests(
        &self,
    ) -> BoxFuture<'static, Result<owncord_proto::payloads::DmRequestList, ApiError>> {
        self.list_requests_impl()
    }

    fn decide_request(
        &self,
        id: owncord_proto::DmRequestId,
        decision: owncord_core::RequestDecision,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        self.decide_request_impl(id, decision)
    }

    fn remove_icon(
        &self,
        channel: ChannelId,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let s = this.run(|st, v| st.remove_group_icon(v, channel.get()))?;
            this.server.settle(s).await
        })
    }
}
