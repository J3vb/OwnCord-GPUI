//! Group DMs as the server keeps them (api.md "Direct Messages", group
//! routes): create, rename, add, remove, owner transfer, icon removal and
//! leave, with the frames the docs promise. Every member gets a
//! `dm_channel_open` from their own seat before the sequenced `group_*`
//! row; the removed member gets a `dm_channel_close` and no row.
//!
//! The fake does not model rate limits, time-outs, blocks or the icon
//! upload. Group rows are sequenced but not kept in the replay ring (the
//! ring is not per audience).

use std::sync::Arc;

use owncord_core::connection::BoxFuture;
use owncord_core::{ApiError, DmSource};
use owncord_proto::payloads::{DmList, DmSummary, OpenDmReply};
use owncord_proto::{ChannelId, UserId};
use serde_json::{Value, json};

use super::{FakeServer, State, frame, rows};

/// A group holds at most this many members.
const MAX_MEMBERS: usize = 10;

/// One group DM.
#[derive(Debug, Clone)]
pub(super) struct Group {
    name: String,
    icon: String,
    owner: i64,
    /// In join order.
    members: Vec<i64>,
    last_message_id: Option<i64>,
    last_message: String,
}

/// A refusal: the HTTP status and the API code.
type Refusal = (u16, Option<&'static str>);

fn refusal(status: u16, code: Option<&'static str>) -> ApiError {
    let api_code = code.and_then(owncord_proto::RestErrorCode::from_wire);
    ApiError::Transport(owncord_transport::TransportError::Http { status, api_code })
}

impl State {
    /// Who is in the group `channel`, in join order.
    pub(super) fn group_member_ids(&self, channel: i64) -> Option<Vec<i64>> {
        self.groups.get(&channel).map(|g| g.members.clone())
    }

    /// The group's summary as `viewer` sees it (everyone but them): like
    /// the server's outside a list, without the last message.
    pub(super) fn group_summary(&self, channel: i64, viewer: i64) -> Option<Value> {
        let g = self.groups.get(&channel)?;
        let others: Vec<Value> = g
            .members
            .iter()
            .filter(|m| **m != viewer)
            .map(|m| rows::dm_user(*m))
            .collect();
        Some(json!({
            "channel_id": channel, "name": g.name, "is_group": true,
            "owner_id": g.owner, "icon": g.icon,
            "recipient": others.first().cloned().unwrap_or_else(rows::nobody),
            "recipients": others,
            "last_message_id": null, "last_message": "", "last_message_at": "",
            "unread_count": 0, "mention_count": 0
        }))
    }

    /// Every group `viewer` is in, as they see them.
    pub(super) fn group_summaries(&self, viewer: i64) -> Vec<Value> {
        self.groups
            .iter()
            .filter(|(_, g)| g.members.contains(&viewer))
            .filter_map(|(c, g)| {
                let mut s = rows::listed_dm(self.group_summary(*c, viewer)?);
                if let Some(id) = g.last_message_id {
                    s["last_message_id"] = json!(id);
                    s["last_message"] = json!(g.last_message);
                    s["last_message_at"] = json!(rows::LATER);
                }
                Some(s)
            })
            .collect()
    }

    /// Sends `text` to every connection of any of `users`.
    pub(super) fn send_to(&mut self, users: &[i64], text: &str) {
        let conns: Vec<u64> = self
            .conns
            .iter()
            .filter(|(_, c)| c.account.as_ref().is_some_and(|a| users.contains(&a.id)))
            .map(|(id, _)| *id)
            .collect();
        for id in conns {
            self.push(id, text.to_owned());
        }
    }

    /// A refreshed `dm_channel_open` to each of `users` from their seat.
    fn open_to(&mut self, channel: i64, users: &[i64]) {
        for u in users {
            if let Some(s) = self.group_summary(channel, *u) {
                self.send_to(&[*u], &frame("dm_channel_open", s, None, None, None));
            }
        }
    }

    /// Writes a `group_*` row and sends it, sequenced, to `audience`.
    fn group_row(
        &mut self,
        channel: i64,
        author: i64,
        kind: &str,
        event: &Value,
        text: String,
        audience: &[i64],
    ) {
        let mid = self.next_msg;
        self.next_msg += 1;
        let name = format!("user{author}");
        let mut msg = rows::message(mid, channel, author, &name, &text);
        msg["timestamp"] = json!(rows::LATER);
        msg["kind"] = json!(kind);
        msg["group_event"] = event.clone();
        self.messages
            .entry(channel)
            .or_default()
            .insert(mid, msg.clone());
        if let Some(g) = self.groups.get_mut(&channel) {
            g.last_message_id = Some(mid);
            g.last_message = text;
        }
        self.seq += 1;
        let seq = self.seq;
        let conns: Vec<u64> = self
            .conns
            .iter()
            .filter(|(_, c)| c.account.as_ref().is_some_and(|a| audience.contains(&a.id)))
            .map(|(id, _)| *id)
            .collect();
        for id in conns {
            self.push_seq(id, seq, "chat_message", &msg);
        }
    }

    /// The group, when `viewer` is in it: 404 otherwise, 400 for a 1:1 DM.
    fn member_group(&self, channel: i64, viewer: i64) -> Result<&Group, Refusal> {
        match self.groups.get(&channel) {
            Some(g) if g.members.contains(&viewer) => Ok(g),
            Some(_) => Err((404, Some("NOT_FOUND"))),
            None if self.dms.contains_key(&channel) => Err((400, Some("BAD_REQUEST"))),
            None => Err((404, Some("NOT_FOUND"))),
        }
    }

    fn owner_group(&self, channel: i64, viewer: i64) -> Result<&Group, Refusal> {
        let g = self.member_group(channel, viewer)?;
        if g.owner == viewer {
            Ok(g)
        } else {
            Err((403, Some("FORBIDDEN")))
        }
    }

    fn create_group(
        &mut self,
        viewer: i64,
        recipients: &[i64],
        name: &str,
    ) -> Result<Value, Refusal> {
        let mut others: Vec<i64> = Vec::new();
        for r in recipients {
            if *r != viewer && !others.contains(r) {
                others.push(*r);
            }
        }
        if !(2..=8).contains(&others.len()) || name.chars().count() > 100 {
            return Err((400, Some("BAD_REQUEST")));
        }
        let channel = self.next_dm;
        self.next_dm += 1;
        let mut members = vec![viewer];
        members.extend(others);
        self.groups.insert(
            channel,
            Group {
                name: name.to_owned(),
                icon: String::new(),
                owner: viewer,
                members: members.clone(),
                last_message_id: None,
                last_message: String::new(),
            },
        );
        self.open_to(channel, &members);
        self.group_summary(channel, viewer)
            .ok_or((404, Some("NOT_FOUND")))
    }

    fn rename_group(&mut self, viewer: i64, channel: i64, name: &str) -> Result<Value, Refusal> {
        let g = self.member_group(channel, viewer)?;
        if name.chars().count() > 100 {
            return Err((400, Some("BAD_REQUEST")));
        }
        if g.name != name {
            let members = g.members.clone();
            if let Some(g) = self.groups.get_mut(&channel) {
                g.name = name.to_owned();
            }
            self.open_to(channel, &members);
            let text = format!("user{viewer} renamed the group to {name}.");
            self.group_row(
                channel,
                viewer,
                "group_rename",
                &json!({ "name": name }),
                text,
                &members,
            );
        }
        self.group_summary(channel, viewer)
            .ok_or((404, Some("NOT_FOUND")))
    }

    fn add_group_members(
        &mut self,
        viewer: i64,
        channel: i64,
        users: &[i64],
    ) -> Result<Value, Refusal> {
        let g = self.member_group(channel, viewer)?;
        if users.is_empty() || users.len() > 9 || users.iter().any(|u| *u <= 0) {
            return Err((400, Some("BAD_REQUEST")));
        }
        let mut fresh: Vec<i64> = Vec::new();
        for u in users {
            if !g.members.contains(u) && !fresh.contains(u) {
                fresh.push(*u);
            }
        }
        if fresh.is_empty() {
            return Err((400, Some("BAD_REQUEST")));
        }
        if g.members.len() + fresh.len() > MAX_MEMBERS {
            return Err((409, Some("GROUP_DM_FULL")));
        }
        let members = {
            let g = self.groups.get_mut(&channel).ok_or((404, None))?;
            g.members.extend(fresh.iter().copied());
            g.members.clone()
        };
        // Every member's open comes first, so an added user never sees a
        // row for a DM they do not know yet.
        self.open_to(channel, &members);
        for u in fresh {
            let text = format!("user{viewer} added user{u} to the group.");
            self.group_row(
                channel,
                viewer,
                "group_add",
                &json!({ "target_user_id": u }),
                text,
                &members,
            );
        }
        self.group_summary(channel, viewer)
            .ok_or((404, Some("NOT_FOUND")))
    }

    fn remove_group_member(
        &mut self,
        viewer: i64,
        channel: i64,
        target: i64,
    ) -> Result<(), Refusal> {
        let g = self.owner_group(channel, viewer)?;
        if target == viewer {
            return Err((400, Some("BAD_REQUEST")));
        }
        if !g.members.contains(&target) {
            return Err((404, Some("NOT_FOUND")));
        }
        let rest = {
            let g = self.groups.get_mut(&channel).ok_or((404, None))?;
            g.members.retain(|m| *m != target);
            g.members.clone()
        };
        self.send_to(
            &[target],
            &frame(
                "dm_channel_close",
                json!({ "channel_id": channel }),
                None,
                None,
                None,
            ),
        );
        self.open_to(channel, &rest);
        let text = format!("user{viewer} removed user{target} from the group.");
        self.group_row(
            channel,
            viewer,
            "group_remove",
            &json!({ "target_user_id": target }),
            text,
            &rest,
        );
        Ok(())
    }

    fn transfer_group_owner(
        &mut self,
        viewer: i64,
        channel: i64,
        target: i64,
    ) -> Result<Value, Refusal> {
        let g = self.owner_group(channel, viewer)?;
        if target == viewer {
            return Err((400, Some("BAD_REQUEST")));
        }
        if !g.members.contains(&target) {
            return Err((404, Some("NOT_FOUND")));
        }
        let members = g.members.clone();
        if let Some(g) = self.groups.get_mut(&channel) {
            g.owner = target;
        }
        // An owner transfer writes no row.
        self.open_to(channel, &members);
        self.group_summary(channel, viewer)
            .ok_or((404, Some("NOT_FOUND")))
    }

    fn remove_group_icon(&mut self, viewer: i64, channel: i64) -> Result<Value, Refusal> {
        let g = self.member_group(channel, viewer)?;
        if !g.icon.is_empty() {
            let members = g.members.clone();
            if let Some(g) = self.groups.get_mut(&channel) {
                g.icon.clear();
            }
            self.open_to(channel, &members);
            let text = format!("user{viewer} removed the group icon.");
            self.group_row(
                channel,
                viewer,
                "group_icon",
                &json!({ "icon_removed": true }),
                text,
                &members,
            );
        }
        self.group_summary(channel, viewer)
            .ok_or((404, Some("NOT_FOUND")))
    }

    /// `DELETE /dms/{id}` on a group: a leave. Ownership passes to the
    /// lowest remaining id; the last leaver deletes the group.
    fn leave_group(&mut self, viewer: i64, channel: i64) -> Result<(), Refusal> {
        self.member_group(channel, viewer)?;
        let rest = {
            let g = self.groups.get_mut(&channel).ok_or((404, None))?;
            g.members.retain(|m| *m != viewer);
            if g.owner == viewer
                && let Some(lowest) = g.members.iter().min().copied()
            {
                g.owner = lowest;
            }
            g.members.clone()
        };
        self.send_to(
            &[viewer],
            &frame(
                "dm_channel_close",
                json!({ "channel_id": channel }),
                None,
                None,
                None,
            ),
        );
        if rest.is_empty() {
            self.groups.remove(&channel);
            self.messages.remove(&channel);
            return Ok(());
        }
        self.open_to(channel, &rest);
        let text = format!("user{viewer} left the group.");
        self.group_row(channel, viewer, "group_leave", &json!({}), text, &rest);
        Ok(())
    }
}

impl FakeServer {
    /// Adds a group DM with an owner and members (in join order; the owner
    /// first if listed), returning its channel id. Not announced.
    pub fn add_group(&self, owner: i64, members: &[i64], name: &str) -> i64 {
        let mut st = self.lock();
        let id = st.next_dm;
        st.next_dm += 1;
        st.groups.insert(
            id,
            Group {
                name: name.to_owned(),
                icon: String::new(),
                owner,
                members: members.to_vec(),
                last_message_id: None,
                last_message: String::new(),
            },
        );
        id
    }

    /// Gives a group an icon URL, silently (the upload is not modelled).
    pub fn set_group_icon(&self, channel: i64, url: &str) {
        if let Some(g) = self.lock().groups.get_mut(&channel) {
            url.clone_into(&mut g.icon);
        }
    }

    /// A group's members in join order, `None` once it is gone.
    pub fn group_members(&self, channel: i64) -> Option<Vec<i64>> {
        self.lock().groups.get(&channel).map(|g| g.members.clone())
    }

    /// A group's owner, `None` once it is gone.
    pub fn group_owner(&self, channel: i64) -> Option<i64> {
        self.lock().groups.get(&channel).map(|g| g.owner)
    }

    /// A group's name, `None` once it is gone.
    pub fn group_name(&self, channel: i64) -> Option<String> {
        self.lock().groups.get(&channel).map(|g| g.name.clone())
    }

    /// Answers the next `times` group routes that reply with a summary
    /// (rename, add, owner, icon) with `204 No Content`: the change and its
    /// frames happen, the body is missing.
    pub fn answer_group_routes_without_body(&self, times: u32) {
        self.lock().group_204 = times;
    }

    /// Holds the replies of the group routes that answer with a summary
    /// until [`FakeServer::release_group_replies`]: the change and its
    /// frames have happened, the answer is still on its way.
    pub fn hold_group_replies(&self) {
        self.inner.gate.send_replace(true);
    }

    /// How many group route replies are waiting on the hold now: a test
    /// waits for this to know its route has run on the server.
    pub fn group_replies_waiting(&self) -> u32 {
        self.lock().group_waiting
    }

    /// Lets the held group replies through.
    pub fn release_group_replies(&self) {
        self.inner.gate.send_replace(false);
    }

    /// The DM routes as user `viewer` calls them: 1:1 DMs as in
    /// [`FakeServer::dms`], plus the group routes and the groups `viewer`
    /// is in.
    pub fn dms_for(&self, viewer: i64) -> Arc<dyn DmSource> {
        Arc::new(super::FakeDms {
            server: self.clone(),
            viewer: Some(viewer),
        })
    }

    /// The reply of a route that answers with a summary: `None` for a
    /// scripted `204`, after the hold (if any) is released.
    async fn settle(&self, summary: Value) -> Result<Option<DmSummary>, ApiError> {
        let mut gate = self.inner.gate.subscribe();
        self.lock().group_waiting += 1;
        let _ = gate.wait_for(|held| !*held).await;
        self.lock().group_waiting -= 1;
        {
            let mut st = self.lock();
            if st.group_204 > 0 {
                st.group_204 -= 1;
                return Ok(None);
            }
        }
        self.reply("PATCH dms", summary).map(Some)
    }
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
