//! Direct messages: the open DMs the server holds, and the DM routes over
//! them and over the groups.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::Arc;

use owncord_core::connection::BoxFuture;
use owncord_core::{ApiError, DmSource};
use owncord_proto::payloads::{DmList, DmSummary, OpenDmReply};
use owncord_proto::{ChannelId, UserId};
use serde_json::{Value, json};

use super::groups::{Refusal, refusal};
use super::{FakeServer, State, frame, rows};

/// When each DM was opened, as the newest message there was then and a
/// number that rises with every one opened.
#[derive(Debug, Default)]
pub(super) struct Opened {
    at: BTreeMap<i64, (i64, u64)>,
    count: u64,
}

/// A DM nobody wrote in, as `dm_channel_open` names it.
pub(super) fn dm_summary(channel: i64, user: i64) -> Value {
    let peer = rows::dm_user(user);
    json!({
        "channel_id": channel, "name": "", "is_group": false, "icon": "",
        "recipient": peer.clone(), "recipients": [peer],
        "last_message_id": null, "last_message": "", "last_message_at": "",
        "unread_count": 0, "mention_count": 0
    })
}

impl State {
    /// Opens a DM with `user` and returns its channel.
    pub(super) fn open_dm(&mut self, user: i64) -> i64 {
        let channel = self.next_dm;
        self.next_dm += 1;
        self.dms.insert(channel, dm_summary(channel, user));
        self.note_opened(channel);
        channel
    }

    pub(super) fn note_opened(&mut self, channel: i64) {
        self.opened.count += 1;
        let place = (self.next_msg - 1, self.opened.count);
        self.opened.at.insert(channel, place);
    }

    pub(super) fn is_dm(&self, channel: i64) -> bool {
        self.dms.contains_key(&channel) || self.groups.contains_key(&channel)
    }

    /// The open DMs of `viewer`, as `ready` and `GET /dms` list them: by
    /// their last message, or by when they were opened without one. Without
    /// a viewer the 1:1 DMs as somebody sees them who read nothing.
    pub(super) fn dm_list(&self, viewer: Option<i64>) -> Vec<Value> {
        let groups = (self.groups.keys())
            .filter(|c| {
                let members = self.group_member_ids(**c).unwrap_or_default();
                viewer.is_some_and(|v| members.contains(&v))
            })
            .filter_map(|c| Some((*c, self.group_summary(*c, viewer?)?)));
        let dms = self.dms.iter().map(|(c, dm)| (*c, dm.clone()));
        let mut list: Vec<((i64, u64), Value)> = dms
            .chain(groups)
            .map(|(channel, summary)| {
                let mut row = self.counted(viewer, channel, summary);
                let Some((id, last)) = self.last_message(channel) else {
                    let opened = self.opened.at.get(&channel);
                    return (opened.copied().unwrap_or_default(), row);
                };
                row["last_message"] = last["content"].clone();
                row["last_message_at"] = last["timestamp"].clone();
                ((id, 0), row)
            })
            .collect();
        list.sort_by_key(|(place, _)| Reverse(*place));
        list.into_iter().map(|(_, row)| row).collect()
    }

    /// Whoever is away now misses what no replay brings, and gets the full
    /// `ready` when they return.
    fn missed_for_good(&mut self) {
        self.replays_from = self.seq + 1;
    }

    /// Sends `dm_channel_open` or `dm_channel_close` to `users`: neither is
    /// sequenced.
    pub(super) fn tell_dm(&mut self, users: &[i64], kind: &str, payload: Value) {
        self.missed_for_good();
        self.send_to(users, &frame(kind, payload, None, None, None));
    }
}

impl FakeServer {
    /// Adds an open 1:1 DM with `user` (in the next `ready` and `GET /dms`)
    /// with `unread` messages in it that nobody posted; returns its channel
    /// id. Not announced: see [`FakeServer::announce_dm`].
    pub fn add_dm(&self, user: i64, unread: u32) -> i64 {
        let mut st = self.lock();
        let id = st.open_dm(user);
        st.reads.starts_with(id, unread);
        id
    }

    /// Forgets a held DM without telling anyone (closed on another device
    /// while this one was away).
    pub fn drop_dm(&self, channel: i64) {
        let mut st = self.lock();
        st.dms.remove(&channel);
        st.missed_for_good();
    }

    /// Sends `dm_channel_open` for a held DM to every authenticated
    /// connection (unsequenced, as the server does).
    pub fn announce_dm(&self, channel: i64) {
        let mut st = self.lock();
        if let Some(summary) = st.dms.get(&channel).cloned() {
            let everyone = st.users();
            st.tell_dm(&everyone, "dm_channel_open", summary);
        }
        drop(st);
        self.touched();
    }

    /// Answers the next `times` DM list reads with a 503.
    pub fn fail_dm_list(&self, times: u32) {
        self.lock().dm_list_failures = times;
    }

    /// The DM routes, served from the held summaries.
    pub fn dms(&self) -> Arc<dyn DmSource> {
        Arc::new(FakeDms {
            server: self.clone(),
            viewer: None,
        })
    }
}

/// The DM routes; `viewer` is the user who calls them (`None`: the shared
/// one-viewer seat of [`FakeServer::dms`], with no group routes).
#[derive(Clone)]
pub(super) struct FakeDms {
    pub(super) server: FakeServer,
    pub(super) viewer: Option<i64>,
}

impl FakeDms {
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

impl DmSource for FakeDms {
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
                st.dm_list(viewer)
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
                None => (st.open_dm(user.get()), true),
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
            let mut st = this.server.lock();
            if st.dms.remove(&channel.get()).is_none() {
                return Err(ApiError::BadReply);
            }
            let closed = json!({ "channel_id": channel.get() });
            let everyone = st.users();
            st.tell_dm(&everyone, "dm_channel_close", closed);
            drop(st);
            this.server.touched();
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
