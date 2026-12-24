//! The faults and switches a test sets for the next connections.

use std::collections::VecDeque;

use serde_json::Value;

/// Faults and switches the next connections follow.
#[derive(Debug, Default, Clone)]
pub struct Script {
    /// Refuse this many auths with `SERVER_BUSY`.
    pub busy: u32,
    /// `retry_after_ms` of each refusal.
    pub busy_ms: u64,
    /// Refuse the next auth with `invalid token`.
    pub reject_auth: bool,
    /// Cut the next authenticated connection after it was sent this many
    /// frames (counting `auth_ok`).
    pub cut_after_frames: Option<usize>,
    /// Answer the next resume with a full `ready` instead of a replay.
    pub force_full: bool,
    /// Skip one `cseq` value on the next sequenced frame, as the server does
    /// after losing a frame; the next resume then gets the full `ready`.
    pub skip_cseq: bool,
    /// Do not answer `chat_send` with `chat_send_ok` (broadcast still goes).
    pub drop_send_ok: bool,
    /// Store the next `chat_send` and cut its connection before anything
    /// about it goes out.
    pub cut_before_ack: bool,
    /// Swallow `chat_send` entirely (no store, no ack).
    pub swallow_sends: bool,
    /// Replay voice changes last, under their own `seq`, as the server does
    /// for a voice room the user cannot read.
    pub voice_replayed_last: bool,
    /// Refuse every `chat_send` with this error code (nothing is stored).
    pub refuse_sends: Option<&'static str>,
    /// Refuse every `presence_update` that sets a custom status with this
    /// error code.
    pub refuse_status: Option<&'static str>,
    /// Refuse the next auth with `protocol_epoch_unsupported`.
    pub refuse_epoch: bool,
    /// Answer the next resume from the buffer even when it asks for
    /// `full_state`.
    pub ignore_full_state: bool,
    /// Replace these keys of the next `auth_ok` (a server this build does
    /// not fully understand).
    pub auth_ok_patch: Option<Value>,
    /// Replace these keys of the next `ready`s, one entry each.
    pub ready_patches: VecDeque<Value>,
    /// Hold each `ready` until `FakeServer::release_ready`.
    pub hold_ready: bool,
    /// The patches above are wrong on purpose: patched frames go out without
    /// the check against the real server's shapes.
    pub patches_are_wrong: bool,
    /// Hold `voice_token` replies until
    /// `FakeServer::release_voice_tokens` (a token in flight).
    pub hold_voice_tokens: bool,
    /// `voice_join` frames wait for `FakeServer::release_voice_joins`.
    pub hold_voice_joins: bool,
    /// Join-to-create hubs: a `voice_join` of the hub seats nobody and is
    /// answered with `voice_moved` (reason `temp_room`) naming the room.
    pub join_to_create: Vec<(i64, i64)>,
    /// Refuse a `voice_join` of these channels with this error code; the
    /// user's current call is untouched.
    pub refuse_joins: Vec<(i64, &'static str)>,
    /// Voice channels with a password: a `voice_join` needs it.
    pub voice_passwords: Vec<(i64, &'static str)>,
    /// The next `voice_join` is taken, and the connection drops before the
    /// client hears of it: the call is waiting for that device's next one, as
    /// the server keeps a call over a short drop.
    pub cut_at_join: bool,
    /// Swallow `voice_join` entirely (no seat, no answer).
    pub swallow_joins: bool,
    /// End a call without the `voice_leave` broadcast, as if it is late.
    pub silent_leaves: bool,
    /// Refuse a `call_ring` in these DMs with this error code.
    pub refuse_rings: Vec<(i64, &'static str)>,
    /// Refuse every `presence_update` with this error code.
    pub refuse_presence: Option<&'static str>,
    /// Refuse every voice moderation command with this error code.
    pub refuse_moderation: Option<&'static str>,
    /// The person to move is reconnecting: they are taken out of voice and
    /// the move is refused.
    pub movers_reconnect: bool,
    /// Keep a session per server voice channel in use, started at this
    /// server time (`None`: a server without them).
    pub voice_sessions_from_ms: Option<i64>,
    /// `voice_config.bitrate` sent to a joiner (`None`: no `voice_config`).
    pub voice_bitrate: Option<u32>,
    /// Answer the next search with this HTTP status instead of results.
    pub search_status: Option<u16>,
    /// Refuse every `reaction_add` with `REACTION_LIMIT`.
    pub refuse_reactions: bool,
    /// Accept this many more reaction frames, then refuse each with
    /// `RATE_LIMITED` (`None`: no limit).
    pub reaction_budget: Option<usize>,
}
