//! One status for every server: who gets a choice made on this computer and
//! when, and what a choice made elsewhere changes. Time is paused.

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

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_client::types::{PresenceChange, UserStatus};
use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams, TeardownKind};
use owncord_core::{
    ConnectionState, DeltaView, LiveAlert, SessionConfig, Warm, WarmSink, WarmStart,
};
use owncord_proto::{SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::time::Instant;

const ME: i64 = 7;
/// Longer than the server's budget for one status.
const SETTLED: Duration = Duration::from_secs(30);

/// The snapshot of one account.
#[derive(Clone, Default)]
struct Saved(Arc<Mutex<Option<WarmStart>>>);

impl WarmSink for Saved {
    fn save(&self, warm: WarmStart) -> Pin<Box<dyn Future<Output = bool> + Send>> {
        *self.0.lock().unwrap() = Some(warm);
        Box::pin(async { true })
    }
}

/// A server with an account of the user.
struct Place {
    name: &'static str,
    server: FakeServer,
    net: MemConnector,
    saved: Saved,
}

impl Place {
    fn new(name: &'static str) -> Self {
        let server = FakeServer::new();
        server.add_account(name, ME, "me");
        // The list of members has the user in it, at every connect.
        server.script(|s| {
            let me = json!({"id": ME, "username": "me", "role": "member", "status": "online"});
            s.ready_patches = vec![json!({"members": [me]}); 4].into();
        });
        Self {
            name,
            net: MemConnector::new(server.clone()),
            server,
            saved: Saved::default(),
        }
    }

    /// What the app sent of the user's status here: the status and whether a
    /// line came with it.
    fn told(&self) -> Vec<(String, bool)> {
        let frames = self.server.client_frames("presence_update");
        let told = |f: &Value| {
            let status = f["payload"]["status"].as_str().unwrap().to_owned();
            (status, f["payload"]["custom_status"].is_string())
        };
        frames.iter().map(told).collect()
    }
}

struct App {
    _client: Client,
    h: ClientHandle,
    views: HashMap<SessionId, DeltaView>,
}

impl App {
    fn start() -> Self {
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        Self {
            h: client.handle(),
            _client: client,
            views: HashMap::new(),
        }
    }

    async fn sign_in(&self, place: &Place) -> SessionId {
        let server = &place.server;
        let params = ConnectParams {
            profile: format!("{}/me", place.name),
            token: SecretString::from(place.name),
            connector: Arc::new(place.net.clone()),
            history: server.history(),
            dms: server.dms(),
            assets: server.assets(),
            warm: Some(Warm {
                seed: place.saved.0.lock().unwrap().clone(),
                sink: Arc::new(place.saved.clone()),
            }),
            search: server.search(),
            profile_source: server.profile(),
            privacy_source: server.privacy(),
            channels_source: server.channel_routes(),
            uploads: server.uploads(),
            config: SessionConfig::default(),
            clock: Arc::new(ManualClock::new(1_800_000_000_000)),
            identity_public_key: None,
            first_sign_in: false,
            leave_owed: false,
            account: None,
            server: None,
            media: None,
        };
        let session = self.h.connect(params).await.unwrap();
        self.connected(session).await;
        session
    }

    async fn connected(&self, session: SessionId) {
        let state = self.h.connection_state(session).unwrap();
        let end = Instant::now() + Duration::from_secs(120);
        while !matches!(*state.borrow(), ConnectionState::Connected { .. }) {
            assert!(Instant::now() < end, "timed out connecting");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn choose(&self, session: SessionId, status: Option<UserStatus>, line: Option<&str>) {
        let change = PresenceChange {
            status,
            custom_status: line.map(str::to_owned),
            ..PresenceChange::default()
        };
        self.h.set_presence(session, change).unwrap();
    }

    /// The status shown on the server of `session`, and whether nothing pops
    /// up, chimes or rings for it.
    fn shown(&mut self, session: SessionId) -> (UserStatus, bool) {
        for g in self.h.deltas().take_all() {
            self.views
                .entry(g.session_id)
                .or_default()
                .apply_all(std::iter::once(&g));
        }
        let view = &self.views[&session];
        let me = UserId::new(ME).unwrap();
        (view.presence[&me].status, view.calls.dnd)
    }
}

fn told(status: &[&str]) -> Vec<(String, bool)> {
    status.iter().map(|s| ((*s).to_owned(), false)).collect()
}

/// A status goes to every server, the line only to the one it was written
/// on, and coming back from an automatic Idle brings the choice back
/// everywhere.
#[tokio::test(start_paused = true)]
async fn a_status_goes_to_every_server_and_the_line_to_one() {
    let (home, work) = (Place::new("home"), Place::new("work"));
    let mut app = App::start();
    let (at_home, at_work) = (app.sign_in(&home).await, app.sign_in(&work).await);
    tokio::time::sleep(SETTLED).await;
    assert_eq!(
        (home.told(), work.told()),
        (vec![], vec![]),
        "no choice yet"
    );

    app.choose(at_home, Some(UserStatus::Dnd), Some("focus"));
    tokio::time::sleep(SETTLED).await;
    assert_eq!(home.told(), [("dnd".to_owned(), true)]);
    assert_eq!(work.told(), told(&["dnd"]));
    assert_eq!(app.shown(at_home), (UserStatus::Dnd, true));
    assert_eq!(app.shown(at_work), (UserStatus::Dnd, true));

    app.choose(at_home, None, Some("lunch"));
    app.h.set_away(true);
    tokio::time::sleep(SETTLED).await;
    assert_eq!(home.told().len(), 2);
    assert_eq!(work.told(), told(&["dnd"]), "nothing new for this one");

    app.choose(at_work, Some(UserStatus::Online), None);
    tokio::time::sleep(SETTLED).await;
    app.h.set_away(true);
    tokio::time::sleep(SETTLED).await;
    assert_eq!(app.shown(at_home).0, UserStatus::Idle);
    app.h.set_away(false);
    tokio::time::sleep(SETTLED).await;
    assert_eq!(work.told(), told(&["dnd", "online", "idle", "online"]));
    assert_eq!(app.shown(at_home), (UserStatus::Online, false));
}

/// Edge case: one server is away while the user chooses, and another is
/// signed in to later. Both get the choice, once.
#[tokio::test(start_paused = true)]
async fn a_server_that_was_away_gets_the_status_when_it_is_back() {
    let (home, work, club) = (Place::new("home"), Place::new("work"), Place::new("club"));
    let mut app = App::start();
    let (at_home, at_work) = (app.sign_in(&home).await, app.sign_in(&work).await);
    work.net.fail_next_dials(2);
    work.server.cut_all();
    tokio::time::sleep(Duration::from_millis(100)).await;
    app.choose(at_home, Some(UserStatus::Dnd), None);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!((home.told(), work.told()), (told(&["dnd"]), vec![]));
    assert!(app.shown(at_work).1, "quiet at once");
    app.connected(at_work).await;
    tokio::time::sleep(SETTLED).await;
    assert_eq!(work.told(), told(&["dnd"]));

    let at_club = app.sign_in(&club).await;
    tokio::time::sleep(SETTLED).await;
    assert_eq!(club.told(), told(&["dnd"]));
    assert_eq!(app.shown(at_club), (UserStatus::Dnd, true));
}

/// Edge case: the account of one server gets another status on another
/// device. It counts for that server alone, and nothing here puts the
/// choice back over it: not a reconnect, nor the next sign-in.
#[tokio::test(start_paused = true)]
async fn another_devices_status_counts_for_its_server_alone() {
    let (home, work) = (Place::new("home"), Place::new("work"));
    let mut app = App::start();
    let (at_home, at_work) = (app.sign_in(&home).await, app.sign_in(&work).await);
    app.choose(at_home, Some(UserStatus::Dnd), None);
    tokio::time::sleep(SETTLED).await;

    home.server.choose_status(ME, "online");
    tokio::time::sleep(SETTLED).await;
    assert_eq!(app.shown(at_home), (UserStatus::Online, false));
    assert_eq!(app.shown(at_work), (UserStatus::Dnd, true));

    home.server.cut_all();
    tokio::time::sleep(SETTLED).await;
    app.connected(at_home).await;
    app.h.teardown(at_home, TeardownKind::SwitchServer).await;
    app.h.ack_session_ended(at_home);
    let again = app.sign_in(&home).await;
    tokio::time::sleep(SETTLED).await;
    assert_eq!(app.shown(again), (UserStatus::Online, false));
    assert_eq!((home.told(), work.told()), (told(&["dnd"]), told(&["dnd"])));

    app.choose(again, Some(UserStatus::Dnd), None);
    tokio::time::sleep(SETTLED).await;
    assert_eq!(
        home.told(),
        told(&["dnd", "dnd"]),
        "the next choice goes out"
    );
}

/// A server that refuses the status says so once, and is quiet all the same
/// while Do Not Disturb is chosen.
#[tokio::test(start_paused = true)]
async fn a_server_that_refuses_the_status_is_told_of_once() {
    let (home, work) = (Place::new("home"), Place::new("work"));
    let mut app = App::start();
    let (at_home, at_work) = (app.sign_in(&home).await, app.sign_in(&work).await);
    work.server
        .script(|s| s.refuse_presence = Some("BAD_REQUEST"));
    app.choose(at_home, Some(UserStatus::Dnd), None);
    tokio::time::sleep(SETTLED).await;
    work.server.cut_all();
    tokio::time::sleep(SETTLED).await;
    let refused = |app: &App| -> Vec<SessionId> {
        let alerts = app.h.alerts().take_all().into_iter();
        let refused = alerts.filter(|(_, a)| matches!(a, LiveAlert::StatusRefused));
        refused.map(|(session, _)| session).collect()
    };
    assert_eq!(refused(&app), [at_work]);
    assert_eq!(work.told(), told(&["dnd"]), "not sent again");
    assert_eq!(app.shown(at_work), (UserStatus::Online, true));

    app.choose(at_home, Some(UserStatus::Online), None);
    tokio::time::sleep(SETTLED).await;
    assert_eq!(app.shown(at_work), (UserStatus::Online, false));
}
