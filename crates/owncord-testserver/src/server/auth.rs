//! Signing in: `auth` with its replay tiers, the `ready` payload, and the
//! status a user shows.

use std::time::Duration;

use serde_json::{Value, json};

use super::wire::patched;
use super::{Out, State, frame, rows};

impl State {
    pub(super) fn ready(&self, viewer: Option<i64>) -> Value {
        let voice: Vec<Value> = self
            .conns
            .values()
            .filter_map(|c| {
                let a = c.account.as_ref()?;
                c.call
                    .map(|ch| rows::listed_voice_state(self.voice_row(ch, a.id, &a.name)))
            })
            .collect();
        let mut ready = rows::ready();
        ready["channels"] = (self.channels.iter())
            .map(|c| self.counted(viewer, c["id"].as_i64().unwrap_or(0), c.clone()))
            .collect();
        ready["members"] = json!(self.population.members);
        ready["roles"] = json!(self.population.roles);
        ready["voice_states"] = json!(voice);
        ready["voice_channel_sessions"] = self
            .voice_sessions
            .iter()
            .filter(|(ch, _)| self.conns.values().any(|c| c.call == Some(**ch)))
            .map(|(_, s)| s.clone())
            .collect();
        ready["dm_channels"] = json!(self.dm_list(viewer));
        ready["threads"] = viewer
            .map(|v| self.followed(v))
            .into_iter()
            .flatten()
            .collect();
        ready
    }

    /// As the server's limiter: one a user every 10 s, the rest refused
    /// with `RATE_LIMITED`. An accepted one is stored and answered with a
    /// `presence` broadcast, except an Idle hidden by another connection of
    /// the user that is active.
    pub(super) fn presence_update(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(user) = self
            .conns
            .get(&conn)
            .and_then(|c| c.account.as_ref())
            .map(|a| a.id)
        else {
            return;
        };
        if let Some(code) = self.script.refuse_presence {
            let refusal = json!({"code": code, "message": "refused"});
            self.push(conn, frame("error", refusal, None, None, id));
            return;
        }
        let now = tokio::time::Instant::now();
        if self
            .presence_at
            .get(&user)
            .is_some_and(|t| now.saturating_duration_since(*t) < Duration::from_secs(10))
        {
            self.push(
                conn,
                frame(
                    "error",
                    json!({"code": "RATE_LIMITED", "message": "too many presence updates"}),
                    None,
                    None,
                    id,
                ),
            );
            return;
        }
        self.presence_at.insert(user, now);
        let sets_text = p["custom_status"].as_str().is_some_and(|t| !t.is_empty());
        if let Some(code) = self.script.refuse_status.filter(|_| sets_text) {
            let refusal = json!({"code": code, "message": "refused"});
            self.push(conn, frame("error", refusal, None, None, id));
            return;
        }
        let status = p["status"].as_str().unwrap_or("online");
        self.set_status(user, Some(conn), status, p.get("custom_status"));
    }

    /// Stores `status` for `user`, as chosen on `conn` (`None`: on a device
    /// that is not connected here). A chosen status counts for all of the
    /// user's connections, an Idle only for its own.
    pub(super) fn set_status(
        &mut self,
        user: i64,
        conn: Option<u64>,
        status: &str,
        custom: Option<&Value>,
    ) {
        self.statuses.insert(user, status.to_owned());
        match custom.and_then(Value::as_str) {
            Some("") => drop(self.status_lines.remove(&user)),
            Some(line) => drop(self.status_lines.insert(user, line.to_owned())),
            None => {}
        }
        let mut hidden = false;
        for (id, c) in &mut self.conns {
            if c.account.as_ref().is_some_and(|a| a.id == user) {
                if status != "idle" || conn == Some(*id) {
                    status.clone_into(&mut c.status);
                } else {
                    hidden |= c.status != "idle";
                }
            }
        }
        if hidden {
            return;
        }
        let line = self.status_lines.get(&user);
        let frame = json!({"user_id": user, "status": status, "custom_status": line,
            "activity": null, "listening": null});
        // Sent to everyone as is; the real server tells others "offline"
        // for an invisible user.
        self.broadcast("presence", frame, None);
    }

    pub(super) fn auth(&mut self, conn: u64, p: &Value) {
        self.auths += 1;
        let token = p["token"].as_str().unwrap_or_default().to_owned();
        let close = |st: &mut Self, code: u16| {
            if let Some(c) = st.conns.remove(&conn) {
                let _ = c.tx.try_send(Out::Close(code));
            }
        };
        let account = self.accounts.get(&token).cloned();
        let reject = std::mem::take(&mut self.script.reject_auth);
        let Some(account) = account.filter(|_| !reject) else {
            self.push(
                conn,
                frame(
                    "auth_error",
                    json!({"message": "invalid token"}),
                    None,
                    None,
                    None,
                ),
            );
            close(self, 1008);
            return;
        };
        let refuse_epoch = std::mem::take(&mut self.script.refuse_epoch);
        if refuse_epoch || p["epoch"].as_u64() != Some(u64::from(owncord_proto::PROTOCOL_EPOCH)) {
            self.push(
                conn,
                frame(
                    "auth_error",
                    json!({"message": "update the client", "code": "protocol_epoch_unsupported",
                           "client_epoch": p["epoch"], "server_epoch": 3, "min_epoch": 3}),
                    None,
                    None,
                    None,
                ),
            );
            close(self, 1008);
            return;
        }
        if self.script.busy > 0 {
            self.script.busy -= 1;
            let ms = self.script.busy_ms;
            self.push(
                conn,
                frame(
                    "error",
                    json!({"code": "SERVER_BUSY", "message": "server busy, retrying shortly", "retry_after_ms": ms}),
                    None,
                    None,
                    None,
                ),
            );
            close(self, 1013);
            return;
        }
        // The same device session reconnecting replaces its older socket.
        let replaced: Vec<u64> = self
            .conns
            .iter()
            .filter(|(id, c)| **id != conn && c.token.as_deref() == Some(token.as_str()))
            .map(|(id, _)| *id)
            .collect();
        for old in replaced {
            self.push(
                old,
                frame(
                    "error",
                    json!({"code": "SESSION_REPLACED", "message": "replaced"}),
                    None,
                    None,
                    None,
                ),
            );
            if let Some(c) = self.conns.remove(&old) {
                let _ = c.tx.try_send(Out::Close(4000));
            }
        }
        let cut_after = self.script.cut_after_frames.take();
        if let Some(c) = self.conns.get_mut(&conn) {
            c.call = self.parked.remove(&token);
            c.account = Some(account.clone());
            c.token = Some(token);
            c.cut_after = cut_after;
            c.focus = p["active_channel_id"].as_i64();
        }
        let last_seq = p["last_seq"].as_u64().unwrap_or(0);
        let ignore_full = std::mem::take(&mut self.script.ignore_full_state);
        let full = (p["full_state"].as_bool().unwrap_or(false) && !ignore_full)
            || std::mem::take(&mut self.script.force_full);
        let replay = !full && self.can_replay(last_seq);
        let status = self
            .statuses
            .get(&account.id)
            .cloned()
            .unwrap_or_else(|| "online".to_owned());
        if let Some(c) = self.conns.get_mut(&conn) {
            c.status.clone_from(&status);
        }
        let mut user = rows::member(account.id, &account.name);
        user["status"] = json!(status);
        let source = if replay { "buffer" } else { "none" };
        let patch = self.script.auth_ok_patch.take();
        let wrong = patch.is_some() && self.script.patches_are_wrong;
        let ok = patched(rows::auth_ok(&user, source), patch);
        self.push_patched(conn, frame("auth_ok", ok, None, None, None), wrong);
        if replay {
            let mut missed: Vec<(u64, String, Value)> = self
                .ring
                .iter()
                .filter(|(s, _, _)| *s > last_seq)
                .cloned()
                .collect();
            if self.script.voice_replayed_last {
                missed.sort_by_key(|(_, kind, _)| kind.starts_with("voice_"));
            }
            for (s, k, v) in missed {
                self.push_seq(conn, s, &k, &v);
            }
            self.resumed_pins(conn);
        } else {
            self.send_ready(conn);
        }
    }

    fn send_ready(&mut self, conn: u64) {
        let patch = self.script.ready_patches.pop_front();
        let viewer = self.author(conn);
        let mut ready = self.ready(viewer);
        if let Some(user) = viewer {
            self.ready_pins(user, &mut ready);
        }
        let wrong = patch.is_some() && self.script.patches_are_wrong;
        let ready = frame("ready", patched(ready, patch), None, None, None);
        if self.script.hold_ready {
            self.held_ready.push((conn, ready, wrong));
        } else {
            self.push_patched(conn, ready, wrong);
        }
    }

    /// Whether the ring has everything that was sent after `last_seq`.
    fn can_replay(&self, last_seq: u64) -> bool {
        let oldest = self.ring.front().map_or(self.seq + 1, |(s, _, _)| *s);
        last_seq >= self.replays_from.max(1) && last_seq <= self.seq && last_seq + 1 >= oldest
    }
}
