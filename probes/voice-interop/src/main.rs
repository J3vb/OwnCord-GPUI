//! E2EE voice interop probe (throwaway, docs/architecture.md section 14).
//!
//! Signs in to an OwnCord server, joins a voice channel over the WebSocket,
//! runs OwnCord's voice E2EE key exchange (announce, holder offers, two key
//! slots, rotation on leave), connects to LiveKit with livekit =0.13.0,
//! publishes a sine tone and reports the decoded level of every remote audio
//! track. Every key error is printed. Output: one JSON object per line; the
//! last line is the summary. Exit code 0 only when the pass condition holds.
//!
//! Protocol rules ported from J3vb/OwnCord (AGPL-3.0):
//! Client/src/features/voice/e2eeAnnounce.ts, e2eeOffer.ts, e2eeEpoch.ts,
//! e2eeSetup.ts, e2eeWorker.ts and docs/protocol.md ("Voice End-to-End
//! Encryption").

mod e2ee;
mod media;
mod tls;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context};
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use livekit::prelude::*;
use livekit::webrtc::native::frame_cryptor::EncryptionState;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

use e2ee::{b64, unb64, Ephemeral, Identity, OfferVersion, Placement};
use media::{Levels, Media};

/// The protocol epoch this probe speaks (OwnCord `PROTOCOL_EPOCH`).
const PROTOCOL_EPOCH: u32 = 2;
/// A staged key is only received with for this long before sending switches.
const KEY_SWITCH_DELAY: Duration = Duration::from_secs(2);

#[derive(Parser, Debug)]
#[command(about = "OwnCord voice E2EE interop probe (livekit =0.13.0)")]
struct Args {
    /// Server base URL, e.g. http://127.0.0.1:8443 or https://host:8443.
    #[arg(long)]
    server: String,
    #[arg(long)]
    user: String,
    /// Password; or set OWNCORD_PROBE_PASSWORD.
    #[arg(long, env = "OWNCORD_PROBE_PASSWORD")]
    password: String,
    /// Voice channel by id.
    #[arg(long)]
    channel_id: Option<i64>,
    /// Voice channel by name (looked up in `ready`).
    #[arg(long)]
    channel: Option<String>,
    /// Accept a self-signed certificate whose SHA-256 (hex, colons allowed) is this.
    #[arg(long)]
    pin: Option<String>,
    /// Seconds to stay in the call after media connects.
    #[arg(long, default_value_t = 20)]
    secs: u64,
    #[arg(long, default_value_t = 440.0)]
    tone_hz: f64,
    /// As key holder, rotate the room key every N seconds (0 = only on leave).
    #[arg(long, default_value_t = 0)]
    rotate_secs: u64,
    /// Pass only if at least this many remote peers are heard.
    #[arg(long, default_value_t = 1)]
    expect_peers: usize,
    /// A peer counts as heard when the median RMS of its decoded seconds reaches this.
    #[arg(long, default_value_t = 300.0)]
    min_rms: f64,
    /// Negative control: give LiveKit a different frame key than the one
    /// exchanged, so no frame should decrypt on either side.
    #[arg(long)]
    wrong_frame_key: bool,
    /// Ignore `direct_url` and reach LiveKit through the server's `/livekit`
    /// path (pinned TLS with --pin).
    #[arg(long)]
    via_proxy: bool,
}

pub fn emit(v: Value) {
    println!("{v}");
}

struct Peer {
    public: Vec<u8>,
    key_slots: bool,
    bound_offers: bool,
    max_epoch: Option<u64>,
}

#[derive(Default)]
struct Counters {
    key_errors: u64,
    announces_verified: u64,
    announces_unverified: u64,
    offers_sent: u64,
    offers_applied: u64,
    rotations: u64,
    server_errors: u64,
}

struct Call {
    me: i64,
    channel: i64,
    identity: Identity,
    eph: Ephemeral,
    holder: bool,
    room_key: Option<[u8; 32]>,
    epoch: u64,
    send_slot: u8,
    pending_switch: Option<(Instant, u8, [u8; 32])>,
    peers: BTreeMap<i64, Peer>,
    roster: BTreeSet<i64>,
    queued_offers: Vec<Value>,
    lk: Option<(String, String)>,
    media: Option<Media>,
    media_since: Option<Instant>,
    counters: Counters,
    wrong_frame_key: bool,
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn send(ws: &mut Ws, kind: &str, payload: Value) -> anyhow::Result<()> {
    ws.send(Message::Text(
        json!({"type": kind, "payload": payload}).to_string().into(),
    ))
    .await?;
    Ok(())
}

fn key_error(call: &mut Call, what: &str, detail: Value) {
    call.counters.key_errors += 1;
    emit(json!({"event": "key_error", "what": what, "detail": detail}));
}

impl Call {
    fn material(&self, key: &[u8; 32]) -> Vec<u8> {
        let mut key = *key;
        if self.wrong_frame_key {
            key[0] ^= 0xff;
        }
        e2ee::frame_key_material(&key)
    }

    fn announce_payload(&self) -> anyhow::Result<Value> {
        let public = b64(self.eph.public());
        let signature = self
            .identity
            .sign_announce(self.me, self.eph.public())
            .map_err(|e| anyhow!(e))?;
        Ok(json!({
            "public_key": public,
            "signature": signature,
            "identity_public_key": self.identity.public_b64(),
            "key_slots": true,
            "bound_offers": true,
        }))
    }

    async fn offer_to(
        &mut self,
        ws: &mut Ws,
        peer_id: i64,
        placement: Placement,
    ) -> anyhow::Result<()> {
        let (Some(room_key), Some(peer)) = (self.room_key, self.peers.get(&peer_id)) else {
            return Ok(());
        };
        let version = OfferVersion::for_peer(peer.key_slots, peer.bound_offers);
        let (encrypted_key, iv) = self
            .eph
            .wrap(
                &peer.public,
                &room_key,
                self.epoch,
                version,
                placement,
                (self.me, peer_id),
            )
            .map_err(|e| anyhow!(e))?;
        send(
            ws,
            "voice_e2ee_offer",
            json!({"target_user_id": peer_id, "encrypted_key": encrypted_key, "iv": iv}),
        )
        .await?;
        self.counters.offers_sent += 1;
        emit(
            json!({"event": "offer_sent", "to": peer_id, "epoch": self.epoch, "version": format!("{version:?}"), "slot": placement.slot, "stage": placement.stage}),
        );
        Ok(())
    }

    /// Holder: new room key to every peer. Staged in the other slot only when
    /// every peer announced `key_slots`; otherwise slot 0 at once.
    async fn rotate(&mut self, ws: &mut Ws, why: &str) -> anyhow::Result<()> {
        let key = e2ee::new_room_key().map_err(|e| anyhow!(e))?;
        self.epoch += 1;
        self.room_key = Some(key);
        self.counters.rotations += 1;
        let staged = !self.peers.is_empty() && self.peers.values().all(|p| p.key_slots);
        let placement = if staged {
            Placement {
                slot: 1 - self.send_slot,
                stage: true,
            }
        } else {
            Placement {
                slot: 0,
                stage: false,
            }
        };
        emit(
            json!({"event": "rotate", "why": why, "epoch": self.epoch, "slot": placement.slot, "stage": placement.stage}),
        );
        for id in self.peers.keys().copied().collect::<Vec<_>>() {
            self.offer_to(ws, id, placement).await?;
        }
        self.install(key, placement);
        Ok(())
    }

    /// Put a room key into LiveKit the way e2eeWorker.ts does.
    fn install(&mut self, key: [u8; 32], placement: Placement) {
        let material = self.material(&key);
        let Some(media) = &self.media else { return };
        if placement.stage && placement.slot != self.send_slot {
            media.stage_key(material, placement.slot);
            self.pending_switch = Some((Instant::now() + KEY_SWITCH_DELAY, placement.slot, key));
        } else {
            media.use_key(material, placement.slot);
            self.send_slot = placement.slot;
            self.pending_switch = None;
        }
    }

    async fn handle_announce(&mut self, ws: &mut Ws, p: &Value) -> anyhow::Result<()> {
        let from = p["user_id"].as_i64().unwrap_or(0);
        if from == self.me || from <= 0 {
            return Ok(());
        }
        let public_b64 = p["public_key"].as_str().unwrap_or_default();
        let signature = p["signature"].as_str().unwrap_or_default();
        match p["identity_public_key"].as_str() {
            Some(identity) => {
                if !e2ee::verify_announce(identity, from, public_b64, signature) {
                    key_error(self, "announce_signature", json!({"from": from}));
                    return Ok(());
                }
                self.counters.announces_verified += 1;
            }
            None => {
                // The current client falls back to the member's published key;
                // a probe has no pins, so it accepts it as unverified.
                self.counters.announces_unverified += 1;
            }
        }
        let public = unb64(public_b64).map_err(|e| anyhow!(e))?;
        let changed = self
            .peers
            .get(&from)
            .map(|p| p.public != public)
            .unwrap_or(true);
        let peer = Peer {
            public,
            key_slots: p["key_slots"].as_bool() == Some(true),
            bound_offers: p["bound_offers"].as_bool() == Some(true),
            max_epoch: if changed {
                None
            } else {
                self.peers[&from].max_epoch
            },
        };
        emit(
            json!({"event": "announce", "from": from, "verified": p["identity_public_key"].is_string(), "key_slots": peer.key_slots, "bound_offers": peer.bound_offers}),
        );
        let old_slots = peer.key_slots;
        self.peers.insert(from, peer);
        self.roster.insert(from);
        if self.holder && from < self.me {
            self.holder = false;
            emit(json!({"event": "stand_down", "lower": from}));
        } else if self.holder && self.room_key.is_some() {
            if !old_slots && self.send_slot != 0 {
                self.rotate(ws, "older peer while on slot 1").await?;
            } else {
                self.offer_to(
                    ws,
                    from,
                    Placement {
                        slot: self.send_slot,
                        stage: false,
                    },
                )
                .await?;
            }
        }
        // Offers that arrived before this peer's key.
        let queued = std::mem::take(&mut self.queued_offers);
        for offer in queued {
            self.handle_offer(&offer).await?;
        }
        Ok(())
    }

    async fn handle_offer(&mut self, p: &Value) -> anyhow::Result<()> {
        let from = p["from_user_id"].as_i64().unwrap_or(0);
        if self.holder && from >= self.me {
            emit(
                json!({"event": "offer_ignored", "from": from, "why": "not lower than our own id"}),
            );
            return Ok(());
        }
        let Some(peer) = self.peers.get(&from) else {
            self.queued_offers.push(p.clone());
            return Ok(());
        };
        let got = match self.eph.unwrap(
            &peer.public,
            p["encrypted_key"].as_str().unwrap_or_default(),
            p["iv"].as_str().unwrap_or_default(),
            from,
            self.me,
        ) {
            Ok(g) => g,
            Err(e) => {
                key_error(self, "offer_unwrap", json!({"from": from, "error": e}));
                return Ok(());
            }
        };
        if let (Some(epoch), Some(max)) = (got.epoch, peer.max_epoch) {
            if epoch < max {
                emit(
                    json!({"event": "offer_ignored", "from": from, "why": "epoch rollback", "epoch": epoch}),
                );
                return Ok(());
            }
        }
        if let Some(peer) = self.peers.get_mut(&from) {
            peer.max_epoch = got.epoch.or(peer.max_epoch);
        }
        if self.holder {
            self.holder = false;
            emit(json!({"event": "stand_down", "lower": from}));
        }
        self.counters.offers_applied += 1;
        if let Some(e) = got.epoch {
            self.epoch = e;
        }
        let placement = got.placement.unwrap_or(Placement {
            slot: 0,
            stage: false,
        });
        emit(
            json!({"event": "offer_applied", "from": from, "epoch": got.epoch, "version": got.version, "slot": placement.slot, "stage": placement.stage}),
        );
        let first = self.room_key.is_none();
        self.room_key = Some(got.room_key);
        if first {
            // No key yet: use it at once, whatever the flag says.
            self.send_slot = placement.slot;
        } else {
            self.install(got.room_key, placement);
        }
        Ok(())
    }

    async fn connect_media(
        &mut self,
        tone_hz: f64,
        pin: &Option<Arc<rustls::ClientConfig>>,
    ) -> anyhow::Result<()> {
        let (Some((url, token)), Some(key)) = (self.lk.clone(), self.room_key) else {
            return Ok(());
        };
        if self.media.is_some() {
            return Ok(());
        }
        if url.starts_with("wss://") {
            if let Some(config) = pin {
                livekit_net::set_ws_client(Arc::new(tls::PinnedWs(config.clone())));
            }
        }
        emit(json!({"event": "livekit_connecting", "url": url, "slot": self.send_slot}));
        let mut media = Media::connect(&url, &token, self.material(&key), self.send_slot).await?;
        media.publish_tone(tone_hz, self.send_slot).await?;
        emit(
            json!({"event": "livekit_connected", "identity": media.room.local_participant().identity().to_string()}),
        );
        self.media = Some(media);
        self.media_since = Some(Instant::now());
        Ok(())
    }
}

fn ws_url(server: &url::Url, path: &str) -> String {
    let scheme = if server.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    let host = server.host_str().unwrap_or("localhost");
    let port = server.port().map(|p| format!(":{p}")).unwrap_or_default();
    format!("{scheme}://{host}{port}{path}")
}

fn median(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

#[tokio::main]
async fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args = Args::parse();
    // One rustls provider for every client (architecture TLS-6).
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    match run(args).await {
        Ok(pass) => std::process::exit(if pass { 0 } else { 1 }),
        Err(e) => {
            emit(json!({"event": "fatal", "error": format!("{e:#}")}));
            std::process::exit(2);
        }
    }
}

async fn run(args: Args) -> anyhow::Result<bool> {
    let server = url::Url::parse(&args.server).context("--server")?;
    let pin = match &args.pin {
        Some(p) => Some(tls::pinned_config(tls::parse_pin(p)?)),
        None => None,
    };
    if server.scheme() == "https" && pin.is_none() {
        bail!("https needs --pin (this probe only talks to self-signed test servers)");
    }

    // REST sign-in.
    let mut http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none());
    if let Some(config) = &pin {
        http = http.use_preconfigured_tls((**config).clone());
    }
    let http = http.build()?;
    let login: Value = http
        .post(server.join("/api/v1/auth/login")?)
        .json(&json!({"username": args.user, "password": args.password}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let token = login["token"]
        .as_str()
        .ok_or_else(|| anyhow!("login: no token (2FA accounts are not supported)"))?
        .to_string();
    let me = login["user"]["id"]
        .as_i64()
        .ok_or_else(|| anyhow!("login: no user id"))?;
    emit(json!({"event": "signed_in", "user_id": me}));

    // WebSocket, epoch 2, per-device identity key.
    let identity = Identity::generate().map_err(|e| anyhow!(e))?;
    let connector = pin.clone().map(tokio_tungstenite::Connector::Rustls);
    let (mut ws, _) = tokio_tungstenite::connect_async_tls_with_config(
        ws_url(&server, "/api/v1/ws"),
        None,
        false,
        connector,
    )
    .await
    .context("WebSocket connect")?;
    send(&mut ws, "auth", json!({"token": token, "last_seq": 0, "epoch": PROTOCOL_EPOCH, "identity_public_key": identity.public_b64()})).await?;

    let mut call = Call {
        me,
        channel: args.channel_id.unwrap_or(0),
        identity,
        eph: Ephemeral::generate().map_err(|e| anyhow!(e))?,
        holder: false,
        room_key: None,
        epoch: 0,
        send_slot: 0,
        pending_switch: None,
        peers: BTreeMap::new(),
        roster: BTreeSet::new(),
        queued_offers: Vec::new(),
        lk: None,
        media: None,
        media_since: None,
        counters: Counters::default(),
        wrong_frame_key: args.wrong_frame_key,
    };
    let levels: Levels = Default::default();
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut last_ping = Instant::now();
    let mut last_rotate = Instant::now();
    let started = Instant::now();
    let mut room_events: Option<tokio::sync::mpsc::UnboundedReceiver<RoomEvent>> = None;

    loop {
        tokio::select! {
            msg = ws.next() => {
                let text = match msg {
                    Some(Ok(Message::Text(t))) => t.to_string(),
                    Some(Ok(Message::Close(c))) => bail!("server closed the WebSocket: {c:?}"),
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => bail!("WebSocket: {e}"),
                    None => bail!("WebSocket ended"),
                };
                let v: Value = serde_json::from_str(&text)?;
                let p = &v["payload"];
                match v["type"].as_str().unwrap_or_default() {
                    "auth_error" => bail!("auth_error: {p}"),
                    "auth_ok" => emit(json!({"event": "auth_ok"})),
                    "ready" => {
                        if call.channel == 0 {
                            let name = args.channel.as_deref().ok_or_else(|| anyhow!("--channel or --channel-id"))?;
                            call.channel = p["channels"].as_array().into_iter().flatten()
                                .find(|c| c["name"].as_str() == Some(name) && c["type"].as_str() == Some("voice"))
                                .and_then(|c| c["id"].as_i64())
                                .ok_or_else(|| anyhow!("no voice channel named {name}"))?;
                        }
                        emit(json!({"event": "voice_join", "channel_id": call.channel}));
                        send(&mut ws, "voice_join", json!({"channel_id": call.channel, "user_initiated": true})).await?;
                    }
                    "voice_token" => {
                        let url = match p["direct_url"].as_str().filter(|_| !args.via_proxy) {
                            Some(d) => d.to_string(),
                            None => ws_url(&server, p["url"].as_str().unwrap_or("/livekit")),
                        };
                        call.lk = Some((url, p["token"].as_str().unwrap_or_default().to_string()));
                        call.holder = p["is_key_holder"].as_bool() == Some(true);
                        emit(json!({"event": "voice_token", "is_key_holder": call.holder}));
                        if call.holder && call.room_key.is_none() {
                            call.room_key = Some(e2ee::new_room_key().map_err(|e| anyhow!(e))?);
                            call.epoch = 1;
                        }
                        let announce = call.announce_payload()?;
                        send(&mut ws, "voice_e2ee_announce", announce).await?;
                        emit(json!({"event": "announce_sent"}));
                    }
                    "voice_state" => {
                        if p["channel_id"].as_i64() == Some(call.channel) {
                            if let Some(id) = p["user_id"].as_i64() { if id != me { call.roster.insert(id); } }
                        }
                    }
                    "voice_leave" => {
                        let id = p["user_id"].as_i64().unwrap_or(0);
                        if id != me && call.roster.remove(&id) {
                            call.peers.remove(&id);
                            emit(json!({"event": "peer_left", "user_id": id}));
                            let lowest = call.roster.iter().next().map(|l| me < *l).unwrap_or(true);
                            if !call.holder && lowest && call.room_key.is_some() {
                                call.holder = true;
                                emit(json!({"event": "became_holder"}));
                            }
                            if call.holder && call.room_key.is_some() && call.media.is_some() {
                                call.rotate(&mut ws, "peer left").await?;
                            }
                        }
                    }
                    "voice_e2ee_announce" => call.handle_announce(&mut ws, p).await?,
                    "voice_e2ee_offer" => call.handle_offer(p).await?,
                    "voice_disconnected" => bail!("voice_disconnected: {p}"),
                    "error" => {
                        call.counters.server_errors += 1;
                        emit(json!({"event": "server_error", "payload": p}));
                    }
                    _ => {}
                }
                if call.media.is_none() && call.room_key.is_some() && call.lk.is_some() {
                    call.connect_media(args.tone_hz, &pin).await?;
                    room_events = call.media.as_mut().and_then(|m| m.events.take());
                }
            }
            ev = async { room_events.as_mut().unwrap().recv().await }, if room_events.is_some() => {
                match ev {
                    Some(RoomEvent::TrackSubscribed { track: RemoteTrack::Audio(track), participant, .. }) => {
                        let identity = participant.identity().to_string();
                        emit(json!({"event": "subscribed", "identity": identity}));
                        tokio::spawn(media::meter(identity, track, levels.clone()));
                    }
                    Some(RoomEvent::E2eeStateChanged { participant, state }) => {
                        let identity = participant.identity().to_string();
                        emit(json!({"event": "e2ee_state", "identity": identity, "state": format!("{state:?}")}));
                        if matches!(state, EncryptionState::EncryptionFailed | EncryptionState::DecryptionFailed | EncryptionState::MissingKey | EncryptionState::InternalError) {
                            key_error(&mut call, "frame_cryptor", json!({"identity": identity, "state": format!("{state:?}")}));
                        }
                    }
                    Some(RoomEvent::Disconnected { reason }) => bail!("LiveKit disconnected: {reason:?}"),
                    Some(_) => {}
                    None => room_events = None,
                }
            }
            _ = tick.tick() => {
                if let Some((at, slot, key)) = call.pending_switch {
                    if Instant::now() >= at && call.room_key == Some(key) {
                        if let Some(m) = &call.media { m.use_slot(slot); }
                        call.send_slot = slot;
                        call.pending_switch = None;
                        emit(json!({"event": "send_slot", "slot": slot}));
                    }
                }
                if last_ping.elapsed() >= Duration::from_secs(25) {
                    send(&mut ws, "ping", json!({})).await?;
                    last_ping = Instant::now();
                }
                if call.holder && args.rotate_secs > 0 && call.media.is_some()
                    && last_rotate.elapsed() >= Duration::from_secs(args.rotate_secs) {
                    call.rotate(&mut ws, "timer").await?;
                    last_rotate = Instant::now();
                }
                if let Some(since) = call.media_since {
                    if since.elapsed() >= Duration::from_secs(args.secs) { break; }
                } else if started.elapsed() >= Duration::from_secs(60) {
                    bail!("no room key and LiveKit connection after 60 s (holder={}, peers={})", call.holder, call.peers.len());
                }
            }
        }
    }

    // Summary: skip the first two seconds of each peer (jitter buffer fill).
    let levels = levels.lock().unwrap().clone();
    let heard: BTreeMap<String, Value> = levels
        .iter()
        .map(|(id, xs)| {
            let tail = if xs.len() > 2 { &xs[2..] } else { &xs[..] };
            (
                id.clone(),
                json!({"seconds": xs.len(), "median_rms": median(tail).round()}),
            )
        })
        .collect();
    let heard_count = levels
        .values()
        .filter(|xs| median(if xs.len() > 2 { &xs[2..] } else { &xs[..] }) >= args.min_rms)
        .count();
    // livekit 0.13 raises no E2eeStateChanged for frames that fail to
    // decrypt with a wrong key (failure tolerance -1): such a peer is only
    // visible as a subscribed track that decodes silence (gotchas G-060).
    let silent: Vec<&String> = levels
        .iter()
        .filter(|(_, xs)| median(if xs.len() > 2 { &xs[2..] } else { &xs[..] }) < args.min_rms)
        .map(|(id, _)| id)
        .collect();
    let c = &call.counters;
    let pass = heard_count >= args.expect_peers && c.key_errors == 0;
    emit(json!({
        "event": "summary",
        "pass": pass,
        "user_id": me,
        "was_key_holder": call.holder,
        "peers_heard": heard_count,
        "silent_peers": silent,
        "levels": heard,
        "key_errors": c.key_errors,
        "announces_verified": c.announces_verified,
        "announces_unverified": c.announces_unverified,
        "offers_sent": c.offers_sent,
        "offers_applied": c.offers_applied,
        "rotations": c.rotations,
        "final_epoch": call.epoch,
        "final_send_slot": call.send_slot,
        "server_errors": c.server_errors,
    }));
    let _ = send(&mut ws, "voice_leave", json!({})).await;
    if let Some(m) = call.media.take() {
        m.close().await;
    }
    let _ = ws.close(None).await;
    Ok(pass)
}
