//! DM message requests as the server keeps them (api.md "Message
//! Requests"; protocol.md `dm_request`): the inbox route, the four
//! decisions and the frames they send.
//!
//! **What is modelled.** A request is created by [`FakeServer::add_dm_request`]
//! (the fake has no per-user trust or `allow_member_dms` rule, so the test
//! says who wrote to whom) and [`FakeServer::stage_dm_request`] (the same,
//! with no frame: it was staged while the viewer was away). Decisions are
//! recipient-only and legal only from `pending` (409 otherwise, 404 for
//! another user's or an unknown request). An accept opens the DM for the
//! recipient (`dm_channel_open`, held message as its last line), then
//! sends `dm_request`; every decision sends `dm_request` with the new state
//! and no preview, to all of the recipient's connections (the real server
//! leaves out none that is not the sender's; a late frame is the harder
//! case for the client). A block also blocks the sender. Rate limits
//! are not modelled.
//!
//! **Races.** [`FakeServer::hold_next_request_reads`] parks the next inbox
//! reads after the server took their snapshot, until
//! [`FakeServer::release_request_reads`]: the answer is stale by the time
//! it arrives. [`FakeServer::decide_request_elsewhere`] is another device
//! deciding; the `_quietly` form sends no frame (it was missed).

use owncord_core::connection::BoxFuture;
use owncord_core::{ApiError, RequestDecision};
use owncord_proto::DmRequestId;
use owncord_proto::payloads::DmRequestList;
use serde_json::{Value, json};

use super::{FakeServer, State, dm_summary, frame};

const STAMP: &str = "2026-12-19T10:00:00Z";
const DECIDED: &str = "2026-12-19T11:00:00Z";

/// One message request.
#[derive(Debug, Clone)]
pub(super) struct Request {
    recipient: i64,
    sender: i64,
    channel: i64,
    message: i64,
    text: String,
    state: &'static str,
}

fn refusal(status: u16) -> ApiError {
    ApiError::Transport(owncord_transport::TransportError::Http {
        status,
        api_code: None,
    })
}

fn sender_json(id: i64) -> Value {
    json!({"id": id, "username": format!("user{id}"), "display_name": "",
        "avatar": format!("https://avatars.invalid/{id}.png")})
}

impl Request {
    fn frame_payload(&self, id: i64, with_preview: bool) -> Value {
        let preview = if with_preview {
            json!({"message_id": self.message, "content": self.text, "timestamp": STAMP})
        } else {
            Value::Null
        };
        json!({
            "id": id, "state": self.state, "channel_id": self.channel,
            "sender": sender_json(self.sender), "preview": preview,
            "created_at": STAMP,
            "decided_at": if self.state == "pending" { Value::Null } else { json!(DECIDED) }
        })
    }

    fn list_item(&self, id: i64) -> Value {
        json!({
            "id": id, "channel_id": self.channel, "sender": sender_json(self.sender),
            "preview": {"message_id": self.message, "content": self.text, "timestamp": STAMP},
            "created_at": STAMP
        })
    }
}

impl State {
    /// The pending requests of `recipient`, newest first, as the inbox
    /// route lists them.
    fn request_inbox(&self, recipient: i64) -> Value {
        let items: Vec<Value> = self
            .dm_requests
            .iter()
            .rev()
            .filter(|(_, r)| r.recipient == recipient && r.state == "pending")
            .map(|(id, r)| r.list_item(*id))
            .collect();
        json!({ "requests": items })
    }

    fn stage_request(&mut self, recipient: i64, sender: i64, text: &str) -> i64 {
        let id = self.next_request;
        self.next_request += 1;
        let channel = self.next_dm;
        self.next_dm += 1;
        let message = self.next_msg;
        self.next_msg += 1;
        self.dm_requests.insert(
            id,
            Request {
                recipient,
                sender,
                channel,
                message,
                text: text.to_owned(),
                state: "pending",
            },
        );
        id
    }

    /// Moves a pending request to `decision`'s state. Sends the frames
    /// when `announce`. `Err` is the HTTP status of the refusal.
    fn transition(
        &mut self,
        recipient: i64,
        id: i64,
        decision: RequestDecision,
        announce: bool,
    ) -> Result<(), u16> {
        let req = match self.dm_requests.get(&id) {
            Some(r) if r.recipient == recipient => r.clone(),
            _ => return Err(404),
        };
        if req.state != "pending" {
            return Err(409);
        }
        let state = match decision {
            RequestDecision::Accept => "accepted",
            RequestDecision::Ignore => "ignored",
            RequestDecision::Delete => "deleted",
            RequestDecision::Block => "blocked",
        };
        if let Some(r) = self.dm_requests.get_mut(&id) {
            r.state = state;
        }
        let mut after = req.clone();
        after.state = state;
        if decision == RequestDecision::Block && !self.blocked.contains(&req.sender) {
            self.blocked.push(req.sender);
        }
        if decision == RequestDecision::Accept {
            let mut dm = dm_summary(req.channel, req.sender, 0);
            dm["last_message_id"] = json!(req.message);
            dm["last_message"] = json!(req.text);
            dm["last_message_at"] = json!(STAMP);
            self.dms.insert(req.channel, dm.clone());
            if announce {
                self.send_to(
                    &[recipient],
                    &frame("dm_channel_open", dm, None, None, None),
                );
            }
        }
        if announce {
            let payload = after.frame_payload(id, false);
            self.send_to(
                &[recipient],
                &frame("dm_request", payload, None, None, None),
            );
        }
        Ok(())
    }
}

impl FakeServer {
    /// `sender` writes to `recipient` for the first time and `recipient`
    /// does not trust them: a request is staged and `recipient`'s
    /// connections get `dm_request` (`pending`, with the held message).
    /// Returns the request id.
    pub fn add_dm_request(&self, recipient: i64, sender: i64, text: &str) -> i64 {
        let mut st = self.lock();
        let id = st.stage_request(recipient, sender, text);
        let payload = st.dm_requests[&id].frame_payload(id, true);
        st.send_to(
            &[recipient],
            &frame("dm_request", payload, None, None, None),
        );
        drop(st);
        self.touched();
        id
    }

    /// As [`FakeServer::add_dm_request`], with no frame: staged while
    /// `recipient` was away. Only the inbox route knows it.
    pub fn stage_dm_request(&self, recipient: i64, sender: i64, text: &str) -> i64 {
        self.lock().stage_request(recipient, sender, text)
    }

    /// Another device of `recipient` decides request `id`: the state
    /// changes and every connection gets the frames.
    ///
    /// # Panics
    ///
    /// When the request is not `recipient`'s or not pending.
    pub fn decide_request_elsewhere(&self, recipient: i64, id: i64, decision: RequestDecision) {
        let out = self.lock().transition(recipient, id, decision, true);
        assert!(out.is_ok(), "request {id} refused: {out:?}");
        self.touched();
    }

    /// As [`FakeServer::decide_request_elsewhere`], but no frame is sent:
    /// it was missed (the device was offline, or the frame was lost).
    ///
    /// # Panics
    ///
    /// As [`FakeServer::decide_request_elsewhere`].
    pub fn decide_request_quietly(&self, recipient: i64, id: i64, decision: RequestDecision) {
        let out = self.lock().transition(recipient, id, decision, false);
        assert!(out.is_ok(), "request {id} refused: {out:?}");
        self.touched();
    }

    /// A request's state (`pending`, `accepted`, `ignored`, `deleted` or
    /// `blocked`); `None` when it never existed.
    pub fn dm_request_state(&self, id: i64) -> Option<&'static str> {
        self.lock().dm_requests.get(&id).map(|r| r.state)
    }

    /// The DM channel a request holds its message in.
    pub fn dm_request_channel(&self, id: i64) -> Option<i64> {
        self.lock().dm_requests.get(&id).map(|r| r.channel)
    }

    /// Inbox reads that reached the server so far.
    pub fn request_reads(&self) -> u32 {
        self.lock().request_reads
    }

    /// Decision calls that reached the server, as `action id` in order.
    pub fn request_calls(&self) -> Vec<String> {
        self.lock().request_calls.clone()
    }

    /// From now on a decision made over REST sends its `dm_request` (and an
    /// accept's `dm_channel_open`) to nobody: the real server sends them to
    /// the recipient's other connections, and a frame may be lost. The
    /// client must not depend on them for its own decision.
    pub fn silence_decision_frames(&self) {
        self.lock().request_frames_off = true;
    }

    /// Parks the next `times` inbox reads after the server took their
    /// snapshot, until [`FakeServer::release_request_reads`]. Reads after
    /// those pass at once.
    pub fn hold_next_request_reads(&self, times: u32) {
        self.lock().request_hold = times;
        self.inner.request_gate.send_replace(true);
    }

    /// Fails the next `times` inbox reads with a 500.
    pub fn fail_next_request_reads(&self, times: u32) {
        self.lock().request_fail = times;
    }

    /// How many inbox reads wait on the hold now.
    pub fn request_reads_waiting(&self) -> u32 {
        self.lock().request_parked
    }

    /// Lets the parked inbox reads answer (with their old snapshots).
    pub fn release_request_reads(&self) {
        self.inner.request_gate.send_replace(false);
    }
}

impl super::FakeDms {
    pub(super) fn list_requests_impl(&self) -> BoxFuture<'static, Result<DmRequestList, ApiError>> {
        let server = self.server.clone();
        let viewer = self.viewer;
        Box::pin(async move {
            let viewer = viewer.ok_or(ApiError::Unavailable)?;
            let (snapshot, parked) = {
                let mut st = server.lock();
                st.request_reads += 1;
                if st.request_fail > 0 {
                    st.request_fail -= 1;
                    return Err(refusal(500));
                }
                let parked = st.request_hold > 0;
                if parked {
                    st.request_hold -= 1;
                    st.request_parked += 1;
                }
                (st.request_inbox(viewer), parked)
            };
            if parked {
                let mut gate = server.inner.request_gate.subscribe();
                let _ = gate.wait_for(|held| !*held).await;
                server.lock().request_parked -= 1;
            }
            serde_json::from_value(snapshot).map_err(|_| ApiError::BadReply)
        })
    }

    pub(super) fn decide_request_impl(
        &self,
        id: DmRequestId,
        decision: RequestDecision,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        let server = self.server.clone();
        let viewer = self.viewer;
        Box::pin(async move {
            let viewer = viewer.ok_or(ApiError::Unavailable)?;
            let out = {
                let mut st = server.lock();
                st.request_calls
                    .push(format!("{} {}", decision.action(), id.get()));
                let announce = !st.request_frames_off;
                st.transition(viewer, id.get(), decision, announce)
            };
            server.touched();
            out.map_err(refusal)
        })
    }
}
