//! DM calls, voice moderation and voice channel sessions as the server
//! keeps them (protocol.md "DM Calls", "Voice Moderation",
//! "voice_channel_session").
//!
//! **What is modelled.** One ring every 3 s per user; a ring from outside
//! the DM's voice channel is refused; a ring and a decline reach the other
//! participants' connections, a decline the user's own too. A moderation
//! command finds its target by who is in voice, a deafen mutes too, and the
//! mute and deafen follow the target into the next channel; a move or
//! disconnect ends the target's call. The first person in a server voice
//! channel starts its session. Rank, permissions and the refusal of a ring
//! before a message request is accepted are the test's to script
//! ([`super::Script::refuse_rings`], [`super::Script::refuse_moderation`]).

use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;

use super::{Account, Out, State, frame, rows};

/// One ring per user in this time.
const RING_WINDOW: Duration = Duration::from_secs(3);

/// What a moderator did to somebody in voice.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Moderated {
    muted: bool,
    deafened: bool,
}

impl State {
    /// The join of `channel` out of `seat` is taken, and its connection drops
    /// ([`super::Script::cut_at_join`]).
    pub(super) fn cut_join(
        &mut self,
        (conn, channel): (u64, i64),
        seat: Option<i64>,
        account: &Account,
    ) {
        if let Some(c) = self.conns.remove(&conn) {
            let _ = c.tx.try_send(Out::Cut);
            self.parked.extend(c.token.map(|token| (token, channel)));
        }
        if let Some(old) = seat {
            let left = json!({"channel_id": old, "user_id": account.id});
            self.broadcast("voice_leave", left, None);
        }
        let row = self.voice_row(channel, account.id, &account.name);
        self.broadcast("voice_state", row, None);
    }

    /// The other participants of the DM `channel`; `None` for anything
    /// that is not a DM of `user`.
    fn call_peers(&self, channel: i64, user: i64) -> Option<Vec<i64>> {
        if let Some(members) = self.group_member_ids(channel) {
            return members
                .contains(&user)
                .then(|| members.into_iter().filter(|m| *m != user).collect());
        }
        let peer = self.dms.get(&channel)?["recipient"]["id"].as_i64()?;
        // The list is one viewer's: the peer rings everybody else.
        if peer == user {
            Some(
                self.accounts
                    .values()
                    .map(|a| a.id)
                    .filter(|a| *a != user)
                    .collect(),
            )
        } else {
            Some(vec![peer])
        }
    }

    fn signal(&mut self, kind: &str, channel: i64, from: i64, to: &[i64]) {
        let name = self
            .accounts
            .values()
            .find(|a| a.id == from)
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let payload = json!({"channel_id": channel, "from_user": from, "username": name});
        let conns: Vec<u64> = self
            .conns
            .iter()
            .filter(|(_, c)| c.account.as_ref().is_some_and(|a| to.contains(&a.id)))
            .map(|(id, _)| *id)
            .collect();
        for conn in conns {
            self.push(conn, frame(kind, payload.clone(), None, None, None));
        }
    }

    pub(super) fn call_ring(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(user) = self.author(conn) else {
            return;
        };
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let now = Instant::now();
        if self
            .rings_at
            .get(&user)
            .is_some_and(|t| now.saturating_duration_since(*t) < RING_WINDOW)
        {
            return self.refuse(conn, id, "RATE_LIMITED");
        }
        self.rings_at.insert(user, now);
        let Some(peers) = self.call_peers(channel, user) else {
            return self.refuse(conn, id, "FORBIDDEN");
        };
        let scripted = self
            .script
            .refuse_rings
            .iter()
            .find(|(c, _)| *c == channel)
            .map(|(_, code)| *code);
        if let Some(code) = scripted {
            return self.refuse(conn, id, code);
        }
        if self.conns.get(&conn).and_then(|c| c.call) != Some(channel) {
            return self.refuse(conn, id, "VOICE_ERROR");
        }
        self.signal("call_incoming", channel, user, &peers);
    }

    pub(super) fn call_decline(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(user) = self.author(conn) else {
            return;
        };
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let Some(mut to) = self.call_peers(channel, user) else {
            return self.refuse(conn, id, "FORBIDDEN");
        };
        to.push(user);
        self.signal("call_declined", channel, user, &to);
    }

    /// The connection `user` is in voice on, and the channel.
    fn in_voice(&self, user: i64) -> Option<(u64, i64)> {
        self.conns
            .iter()
            .filter(|(_, c)| c.account.as_ref().is_some_and(|a| a.id == user))
            .find_map(|(id, c)| c.call.map(|ch| (*id, ch)))
    }

    /// The `voice_state` of `user` in `channel`, with what a moderator set.
    pub(super) fn voice_row(&self, channel: i64, user: i64, name: &str) -> Value {
        let mut v = rows::voice_state(channel, user, name);
        let m = self.moderated.get(&user).copied().unwrap_or_default();
        v["server_muted"] = json!(m.muted);
        v["server_deafened"] = json!(m.deafened);
        v["deafened"] = json!(m.deafened);
        v
    }

    pub(super) fn voice_moderate(&mut self, kind: &str, conn: u64, p: &Value, id: Option<&str>) {
        if self.author(conn).is_none() {
            return;
        }
        if let Some(code) = self.script.refuse_moderation {
            return self.refuse(conn, id, code);
        }
        let user = p["user_id"].as_i64().unwrap_or(0);
        let Some((target, channel)) = self.in_voice(user) else {
            return self.refuse(conn, id, "VOICE_ERROR");
        };
        if let Some(asked) = p["channel_id"].as_i64()
            && asked != channel
        {
            return self.refuse(conn, id, "VOICE_ERROR");
        }
        match kind {
            "voice_mod_mute" | "voice_mod_deafen" => {
                let m = self.moderated.entry(user).or_default();
                if kind == "voice_mod_mute" {
                    m.muted = p["muted"].as_bool().unwrap_or(false);
                } else {
                    m.deafened = p["deafened"].as_bool().unwrap_or(false);
                    m.muted |= m.deafened;
                }
                let name = self
                    .conns
                    .get(&target)
                    .and_then(|c| c.account.as_ref())
                    .map(|a| a.name.clone())
                    .unwrap_or_default();
                let row = self.voice_row(channel, user, &name);
                self.broadcast("voice_state", row, None);
            }
            _ => {
                self.voice_leave(target);
                if kind == "voice_mod_move" && self.script.movers_reconnect {
                    return self.refuse(conn, id, "VOICE_ERROR");
                }
                let (kind, payload) = if kind == "voice_mod_move" {
                    let mover = self.author(conn);
                    (
                        "voice_moved",
                        json!({"to_channel_id": p["to_channel_id"], "by_user_id": mover}),
                    )
                } else {
                    let reason = "You were disconnected from voice by a moderator";
                    (
                        "voice_disconnected",
                        json!({"channel_id": channel, "reason": reason}),
                    )
                };
                self.push(target, frame(kind, payload, None, None, None));
            }
        }
    }

    pub(super) fn voice_status_set(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(user) = self.author(conn) else {
            return;
        };
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        if self.conns.get(&conn).and_then(|c| c.call) != Some(channel) {
            return self.refuse(conn, id, "VOICE_ERROR");
        }
        let status = p["status"].as_str().unwrap_or_default().trim().to_owned();
        let Some(session) = self.voice_sessions.get_mut(&channel) else {
            return self.refuse(conn, id, "BAD_REQUEST");
        };
        self.voice_rev += 1;
        session["status_by"] = json!(if status.is_empty() { 0 } else { user });
        session["status"] = json!(status);
        session["rev"] = json!(self.voice_rev);
        let session = session.clone();
        self.broadcast("voice_channel_session", session, None);
    }

    /// Somebody joined `channel`: the first one in a server voice channel
    /// starts its session.
    pub(super) fn voice_session_joined(&mut self, channel: i64) {
        let server_channel = self
            .channels
            .iter()
            .any(|c| c["id"].as_i64() == Some(channel));
        if !server_channel || self.voice_sessions.contains_key(&channel) {
            return;
        }
        let Some(started_at_ms) = self.script.voice_sessions_from_ms else {
            return;
        };
        self.voice_rev += 1;
        let session = json!({"channel_id": channel, "started_at_ms": started_at_ms,
            "status": "", "status_by": 0, "rev": self.voice_rev});
        self.voice_sessions.insert(channel, session.clone());
        self.broadcast("voice_channel_session", session, None);
    }

    /// Drops the sessions of channels nobody is in; nothing is sent.
    pub(super) fn voice_sessions_left(&mut self) {
        let used: Vec<i64> = self.conns.values().filter_map(|c| c.call).collect();
        self.voice_sessions.retain(|c, _| used.contains(c));
    }
}
