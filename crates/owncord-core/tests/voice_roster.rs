//! Who is in voice, as the frames, the screen and the voice signals tell it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use owncord_core::{
    ConnectionState, DeltaKind, DeltaView, RosterCounts, ServerSession, SessionCommand,
    SessionConfig, SessionHandle, SessionParams, SharedAccumulator, VisiblePanes, VoiceSignal,
};
use owncord_proto::payloads::VoiceStateRow;
use owncord_proto::{ChannelId, SessionId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "device-a";
const ME: i64 = 7;
/// A voice channel of the server.
const VOICE: i64 = 10;
/// A group DM.
const GROUP: i64 = 40;

struct Harness {
    server: FakeServer,
    session: Option<ServerSession>,
    handle: SessionHandle,
    acc: Arc<SharedAccumulator>,
    view: DeltaView,
    counts: RosterCounts,
    voice: mpsc::Receiver<VoiceSignal>,
    /// Who is in which channel by the signals alone, as the call held in
    /// each of them hears it.
    heard: BTreeSet<(i64, i64)>,
    resyncs: usize,
    _panes: watch::Sender<VisiblePanes>,
}

impl Harness {
    async fn connected(voice_cap: usize) -> Self {
        let server = FakeServer::new();
        server.add_account(TOKEN, ME, "me");
        let sid = SessionId::new(1).unwrap();
        let acc = Arc::new(SharedAccumulator::new(|| {}));
        let (voice_tx, voice) = mpsc::channel(voice_cap);
        let (panes, panes_rx) = watch::channel(VisiblePanes {
            session_id: Some(sid),
            ..VisiblePanes::default()
        });
        let session = ServerSession::spawn(SessionParams {
            session_id: sid,
            token: SecretString::from(TOKEN),
            identity_public_key: None,
            config: SessionConfig::default(),
            connector: Arc::new(MemConnector::new(server.clone())),
            history: server.history(),
            dms: server.dms_for(ME),
            assets: server.assets(),
            profile_source: server.profile(),
            privacy_source: server.privacy(),
            channels_source: server.channel_routes(),
            warm: None,
            unsent: None,
            clock: Arc::new(ManualClock::new(1_800_000_000_000)),
            sink: acc.clone(),
            alerts: None,
            voice: voice_tx,
            panes: panes_rx,
            first_sign_in: false,
            leave_owed: false,
            rng_seed: Some(42),
            parent: CancellationToken::new(),
        });
        let mut h = Self {
            server,
            handle: session.handle(),
            session: Some(session),
            acc,
            view: DeltaView::default(),
            counts: RosterCounts::default(),
            voice,
            heard: BTreeSet::new(),
            resyncs: 0,
            _panes: panes,
        };
        h.settle().await;
        assert!(matches!(
            *h.handle.state().borrow(),
            ConnectionState::Connected { .. }
        ));
        h
    }

    /// Lets everything sent so far arrive (the paused clock moves on only
    /// when nobody has work left) and takes it in.
    async fn settle(&mut self) {
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_millis(1)).await;
            self.hear();
        }
        let groups = self.acc.take_all();
        for d in groups.iter().flat_map(|g| g.deltas.iter()) {
            if let DeltaKind::VoiceRosterChanged { counts, .. } = &d.kind {
                self.counts = counts.clone();
            }
        }
        self.view.apply_all(groups.iter());
    }

    fn hear(&mut self) {
        let of = |r: &VoiceStateRow| (r.channel_id.get(), r.user_id.get());
        while let Ok(sig) = self.voice.try_recv() {
            match sig {
                VoiceSignal::State(row) => {
                    self.heard.insert(of(&row));
                }
                VoiceSignal::Left { channel, user } => {
                    self.heard.remove(&(channel.get(), user.get()));
                }
                VoiceSignal::Ready { roster, .. } => {
                    self.heard = roster.iter().map(of).collect();
                }
                VoiceSignal::Resync { roster, .. } => {
                    self.resyncs += 1;
                    self.heard = roster.iter().map(of).collect();
                }
                _ => {}
            }
        }
    }

    /// The others by the signals, and on the screen.
    fn others(&self) -> [Vec<(i64, i64)>; 2] {
        let others = |all: BTreeSet<(i64, i64)>| -> Vec<(i64, i64)> {
            all.into_iter().filter(|(_, user)| *user != ME).collect()
        };
        let shown = self.view.voice.iter();
        [
            others(self.heard.clone()),
            others(
                shown
                    .map(|r| (r.channel_id.get(), r.user_id.get()))
                    .collect(),
            ),
        ]
    }

    /// Moves with each join that sounds in a call held in `channel`.
    fn joins(&self, channel: i64) -> u64 {
        self.counts.joins_in(ChannelId::new(channel).unwrap())
    }

    /// Sends `texts` in one burst; returns whether a join in [`VOICE`] was
    /// among them.
    async fn burst(&mut self, texts: &[String]) -> bool {
        let before = self.joins(VOICE);
        texts.iter().for_each(|text| self.server.inject(text));
        self.settle().await;
        self.joins(VOICE) != before
    }

    fn join(&self, channel: i64) {
        let join = SessionCommand::VoiceJoin {
            request: owncord_core::new_request_id(),
            channel: ChannelId::new(channel).unwrap(),
            user_initiated: true,
            password: None,
        };
        self.handle.command(join).unwrap();
    }

    /// The connection drops and comes back with a `ready` that lists `rows`.
    async fn reconnect(&mut self, rows: Vec<Value>) {
        self.server.script(|s| {
            s.force_full = true;
            s.ready_patches.push_back(json!({"voice_states": rows}));
        });
        self.server.cut_all();
        tokio::time::sleep(Duration::from_secs(60)).await;
        self.settle().await;
    }

    async fn finish(mut self) {
        let s = self.session.take().unwrap();
        let _ = s.finish(Duration::from_secs(2)).await;
    }
}

fn row(user: i64, channel: i64) -> Value {
    json!({
        "channel_id": channel, "user_id": user, "username": format!("u{user}"),
        "muted": false, "deafened": false, "camera": false, "screenshare": false,
        "server_muted": false, "server_deafened": false,
    })
}

fn listed(user: i64, channel: i64) -> Value {
    let mut row = row(user, channel);
    row.as_object_mut().unwrap().remove("username");
    row
}

fn frame(kind: &str, payload: &Value) -> String {
    json!({"type": kind, "payload": payload}).to_string()
}

fn state(user: i64, channel: i64) -> String {
    frame("voice_state", &row(user, channel))
}

fn leave(user: i64, channel: i64) -> String {
    let payload = json!({"channel_id": channel, "user_id": user});
    frame("voice_leave", &payload)
}

fn roster(channel: i64, states: &[Value]) -> String {
    let payload = json!({"channel_id": channel, "states": states, "keys": [], "watching": []});
    frame("voice_roster", &payload)
}

fn channel(kind: &str, id: i64) -> String {
    let payload = json!({
        "id": id, "name": "room", "type": "voice", "position": 1, "category": "",
        "category_id": 0, "category_position": 0, "topic": "",
    });
    frame(kind, &payload)
}

fn group_open(id: i64) -> String {
    let payload = json!({
        "channel_id": id, "name": "group", "is_group": true, "icon": "", "owner_id": ME,
        "recipient": {"id": 2, "username": "u2", "display_name": "", "avatar": "",
            "status": "online"},
        "participants": [], "last_message_id": null, "last_message": "",
        "last_message_at": "", "unread_count": 0, "mention_count": 0,
        "last_read_message_id": 0,
    });
    frame("dm_channel_open", &payload)
}

/// A small generator (xorshift), so that a failing order comes again.
struct Rolls(u64);

impl Rolls {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn of(&mut self, list: &[i64]) -> i64 {
        list[usize::try_from(self.below(list.len() as u64)).unwrap()]
    }
}

/// One of everything that can change who is in voice, or could seem to.
async fn anything(h: &mut Harness, r: &mut Rolls) -> String {
    let (user, at) = (r.of(&[ME, ME, 2, 3, 99]), r.of(&[VOICE, 11, GROUP]));
    let text = match r.below(16) {
        0..=4 => state(user, at),
        5 | 6 => leave(user, at),
        7 => roster(at, &[row(2, at), row(99, r.of(&[at, 11]))]),
        8 | 9 => group_open(at),
        10 | 11 => frame("dm_channel_close", &json!({"channel_id": at})),
        12 => channel(
            ["channel_create", "channel_update"][usize::from(user == ME)],
            at,
        ),
        13 => frame("channel_delete", &json!({"id": at})),
        14 => {
            h.join(at);
            return format!("join {at}");
        }
        _ => {
            // The same user twice, and one entry that cannot be read.
            let mut rows = vec![
                listed(user, at),
                listed(2, 11),
                listed(2, r.of(&[VOICE, 11])),
            ];
            if user == 3 {
                rows.push(json!({"channel_id": "?"}));
            }
            h.server.script(|s| s.patches_are_wrong = true);
            h.reconnect(rows.clone()).await;
            return format!("ready {rows:?}");
        }
    };
    h.server.inject_wrong(&text);
    text
}

/// Whatever changes who is in voice, in whatever order: the signals alone
/// tell who is in which channel, also when the queue was too full for them.
#[tokio::test(start_paused = true)]
async fn the_signals_add_up_to_the_roster_on_the_screen() {
    for (seed, queue) in (1..=24).flat_map(|seed| [(seed, 256), (seed, 1)]) {
        let mut h = Harness::connected(queue).await;
        let mut r = Rolls(seed * 0x9E37_79B9_7F4A);
        let mut so_far = Vec::new();
        for _ in 0..50 {
            so_far.push(anything(&mut h, &mut r).await);
            h.settle().await;
            let [heard, shown] = h.others();
            assert_eq!(heard, shown, "seed {seed}, queue {queue}: {so_far:#?}");
        }
        assert!(queue > 1 || h.resyncs > 0, "a full queue owes a resync");
        h.finish().await;
    }
}

/// The call of a group that is opened again starts from nobody, for the
/// screen and for a call that was held there.
#[tokio::test(start_paused = true)]
async fn a_forgotten_call_is_signalled_as_left() {
    let mut h = Harness::connected(256).await;
    for text in [state(99, VOICE), state(2, VOICE), state(ME, 11)] {
        h.server.inject(&text);
    }
    h.settle().await;
    assert_eq!(h.others()[0], [(VOICE, 2), (VOICE, 99)]);
    h.server.inject_wrong(&group_open(VOICE));
    h.settle().await;
    assert_eq!(h.others(), [vec![], vec![]]);
    h.finish().await;
}

/// Whoever comes into the channel of the call counts, however short the
/// visit and wherever the server puts the user meanwhile.
#[tokio::test(start_paused = true)]
async fn a_visit_counts_wherever_the_user_is_shown() {
    let mut h = Harness::connected(256).await;
    h.join(VOICE);
    h.settle().await;
    let visit = [state(99, VOICE), leave(99, VOICE)];
    assert!(h.burst(&visit).await);
    let moved = [
        state(ME, 11),
        state(99, VOICE),
        state(ME, VOICE),
        leave(99, VOICE),
    ];
    assert!(h.burst(&moved).await);
    assert!(!h.burst(&[state(ME, VOICE)]).await);
    assert!(!h.burst(&[state(99, 11), state(2, 11)]).await, "elsewhere");
    h.finish().await;
}

/// The list of who is in the channel belongs to a join: it is silent then,
/// and not read at any other time.
#[tokio::test(start_paused = true)]
async fn who_was_there_is_told_once_a_join() {
    let mut h = Harness::connected(256).await;
    let refused = |h: &Harness| {
        let counters = h.handle.counters();
        counters.voice_frames_refused.load(Ordering::SeqCst)
    };
    let list = || roster(VOICE, &[row(2, VOICE), row(3, VOICE)]);
    assert!(!h.burst(&[list()]).await);
    assert_eq!((h.others()[1].len(), refused(&h)), (0, 2), "no join");

    h.join(VOICE);
    h.settle().await;
    assert!(!h.burst(&[list()]).await, "there before the user");
    assert_eq!((h.others()[1].len(), refused(&h)), (2, 2));
    // Somebody who left may be listed again, but not in silence; nor may
    // anybody long after the join.
    let back = [leave(3, VOICE), list()];
    assert!(h.burst(&back).await);
    let config = json!({"channel_id": VOICE, "quality": "high", "bitrate": 64_000,
        "max_users": 0});
    let late = roster(VOICE, &[row(99, VOICE)]);
    assert!(!h.burst(&[frame("voice_config", &config), late]).await);
    assert_eq!((h.others()[1].len(), refused(&h)), (2, 3), "all told");

    h.join(11);
    tokio::time::sleep(Duration::from_secs(11)).await;
    h.settle().await;
    let before = h.joins(11);
    h.server.inject(&roster(11, &[row(4, 11)]));
    h.settle().await;
    assert!(h.joins(11) != before && h.heard.contains(&(11, 4)));
    h.finish().await;
}

/// Whoever left the channel since the user joined it, in whatever way, is
/// news when the join lists them again; that somebody left makes no news of
/// the others.
#[tokio::test(start_paused = true)]
async fn who_left_since_the_join_is_not_listed_in_silence() {
    let forgotten = vec![state(ME, 11), group_open(VOICE)];
    for way in [vec![leave(99, VOICE)], vec![state(99, 11)], forgotten] {
        let mut h = Harness::connected(256).await;
        h.burst(&[state(99, VOICE)]).await;
        h.join(VOICE);
        h.settle().await;
        let list = |user| roster(VOICE, &[row(user, VOICE)]);
        assert!(!h.burst(&[list(99)]).await);
        way.iter().for_each(|text| h.server.inject_wrong(text));
        assert!(!h.burst(&[list(2)]).await, "{way:?}");
        assert!(!h.others()[1].contains(&(VOICE, 99)), "{way:?}");
        assert!(h.burst(&[list(99)]).await, "{way:?}");
        h.finish().await;
    }
}

/// A new connection lists everybody again: only who was not there before it
/// counts as a join.
#[tokio::test(start_paused = true)]
async fn after_a_reconnect_only_somebody_new_counts() {
    let mut h = Harness::connected(256).await;
    h.join(VOICE);
    h.settle().await;
    h.burst(&[state(2, VOICE), state(3, VOICE)]).await;
    let before = h.joins(VOICE);
    h.reconnect(vec![listed(ME, VOICE), listed(2, VOICE)]).await;
    assert_eq!((h.joins(VOICE), h.others()[1].len()), (before, 1));
    let rows = [ME, 2, 99].map(|user| listed(user, VOICE));
    h.reconnect(rows.to_vec()).await;
    assert!(h.joins(VOICE) > before);
    h.finish().await;
}
