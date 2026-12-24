//! The call: one per account, joining and leaving it, its token, and the
//! replies a test holds back.

use serde_json::{Value, json};

use super::{FakeServer, MOVED, State, frame};

impl FakeServer {
    /// Sends the `ready` frames held back by `Script::hold_ready`, and
    /// stops holding.
    pub fn release_ready(&self) {
        let mut st = self.lock();
        st.script.hold_ready = false;
        for (conn, text, wrong) in std::mem::take(&mut st.held_ready) {
            st.push_patched(conn, text, wrong);
        }
        drop(st);
        self.touched();
    }

    /// Sends the `voice_token` replies held back by
    /// `Script::hold_voice_tokens`.
    pub fn release_voice_tokens(&self) {
        let mut st = self.lock();
        let held = std::mem::take(&mut st.held_tokens);
        for (conn, text) in held {
            st.push(conn, text);
        }
        drop(st);
        self.touched();
    }

    /// Answers the joins held back by `Script::hold_voice_joins`, in
    /// order, and stops holding.
    pub fn release_voice_joins(&self) {
        let mut st = self.lock();
        st.script.hold_voice_joins = false;
        let held = std::mem::take(&mut st.held_joins);
        for (conn, p, id) in held {
            st.voice_join(conn, &p, id.as_deref());
        }
        drop(st);
        self.touched();
    }

    /// Which channel the call held by a connection of device `token` is in.
    pub fn call_of_token(&self, token: &str) -> Option<i64> {
        self.lock()
            .conns
            .values()
            .filter(|c| c.token.as_deref() == Some(token))
            .find_map(|c| c.call)
    }

    /// Which channel the account's call is in on connection `conn`.
    pub fn call_of(&self, conn: u64) -> Option<i64> {
        self.lock().conns.get(&conn).and_then(|c| c.call)
    }
}

impl State {
    pub(super) fn voice_join(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(account) = self.conns.get(&conn).and_then(|c| c.account.clone()) else {
            return;
        };
        if self.script.swallow_joins {
            return;
        }
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let seat = self.conns.get(&conn).and_then(|c| c.call);
        if let Some(code) = self.join_refusal(channel, seat, p["password"].as_str()) {
            let refusal = json!({"code": code, "message": "refused"});
            self.push(conn, frame("error", refusal, None, None, id));
            return;
        }
        if let Some((_, room)) = self
            .script
            .join_to_create
            .iter()
            .find(|(hub, _)| *hub == channel)
            .copied()
        {
            // protocol.md "voice_moved": the hub's join opens the member's
            // room and touches no call.
            self.push(
                conn,
                frame(
                    "voice_moved",
                    json!({"to_channel_id": room, "reason": "temp_room"}),
                    None,
                    None,
                    None,
                ),
            );
            return;
        }
        if std::mem::take(&mut self.script.cut_at_join) {
            self.cut_join((conn, channel), seat, &account);
            return;
        }
        // One call per account: move it from any other connection.
        let holders: Vec<(u64, i64)> = self
            .conns
            .iter()
            .filter(|(cid, c)| {
                **cid != conn && c.account.as_ref().is_some_and(|a| a.id == account.id)
            })
            .filter_map(|(cid, c)| c.call.map(|ch| (*cid, ch)))
            .collect();
        for (old, old_channel) in holders {
            self.push(
                old,
                frame(
                    "voice_disconnected",
                    json!({"channel_id": old_channel, "reason": MOVED}),
                    None,
                    None,
                    None,
                ),
            );
            if let Some(c) = self.conns.get_mut(&old) {
                c.call = None;
            }
            if old_channel != channel {
                self.broadcast(
                    "voice_leave",
                    json!({"channel_id": old_channel, "user_id": account.id}),
                    None,
                );
            }
        }
        if let Some(old) = seat {
            // A switch: the server leaves the old channel itself.
            self.broadcast(
                "voice_leave",
                json!({"channel_id": old, "user_id": account.id}),
                None,
            );
        }
        if let Some(c) = self.conns.get_mut(&conn) {
            c.call = Some(channel);
        }
        // Like the real one, it does not name the join it answers.
        let token = frame(
            "voice_token",
            json!({"channel_id": channel, "token": "lk-token", "url": "/livekit",
                "direct_url": "", "is_key_holder": true}),
            None,
            None,
            None,
        );
        if self.script.hold_voice_tokens {
            self.held_tokens.push((conn, token));
        } else {
            self.push(conn, token);
        }
        self.voice_sessions_left();
        let row = self.voice_row(channel, account.id, &account.name);
        self.broadcast("voice_state", row, None);
        self.voice_session_joined(channel);
        if let Some(bitrate) = self.script.voice_bitrate {
            let config = json!({"channel_id": channel, "quality": "high", "bitrate": bitrate,
                "max_users": 0});
            self.push(conn, frame("voice_config", config, None, None, None));
        }
    }

    /// Why a `voice_join` of `channel` is refused, before anything changes.
    fn join_refusal(
        &self,
        channel: i64,
        seat: Option<i64>,
        password: Option<&str>,
    ) -> Option<&'static str> {
        let listed = |list: &[(i64, &'static str)]| {
            list.iter()
                .find(|(c, _)| *c == channel)
                .map(|(_, value)| *value)
        };
        if let Some(code) = listed(&self.script.refuse_joins) {
            return Some(code);
        }
        match (listed(&self.script.voice_passwords), password) {
            (Some(_), None) => return Some("PASSWORD_REQUIRED"),
            (Some(wanted), Some(given)) if wanted != given => return Some("WRONG_PASSWORD"),
            _ => {}
        }
        (seat == Some(channel)).then_some("ALREADY_JOINED")
    }

    /// A fresh token for the call this connection holds.
    pub(super) fn voice_token_refresh(&mut self, conn: u64) {
        let Some(channel) = self.conns.get(&conn).and_then(|c| c.call) else {
            return;
        };
        self.push(
            conn,
            frame(
                "voice_token",
                json!({"channel_id": channel, "token": "lk-token-2", "url": "/livekit",
                    "is_key_holder": false}),
                None,
                None,
                None,
            ),
        );
    }

    pub(super) fn voice_leave(&mut self, conn: u64) {
        let Some(c) = self.conns.get_mut(&conn) else {
            return;
        };
        let (Some(ch), Some(a)) = (c.call.take(), c.account.clone()) else {
            return;
        };
        self.voice_sessions_left();
        if self.script.silent_leaves {
            return;
        }
        self.broadcast(
            "voice_leave",
            json!({"channel_id": ch, "user_id": a.id}),
            None,
        );
    }
}
