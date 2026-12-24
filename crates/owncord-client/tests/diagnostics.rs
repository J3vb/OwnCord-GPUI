//! What Settings > Diagnostics & logs reads from a running client: the sign
//! of life on the live connection, the event log and the report.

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

use std::sync::Arc;
use std::time::Duration;

use owncord_client::connection_test::{StageDetail, StageResult, StageStatus, TestStage};
use owncord_client::diagnostics::{AppFacts, Card, Drawing, report, voice_state};
use owncord_client::event_log::EventLog;
use owncord_client::platform::System;
use owncord_client::{
    Client, ClientError, ClientHandle, ClientTimings, ConnectParams, ProfileStore,
};
use owncord_core::{ConnectionState, SessionConfig};
use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{
    CallOwnership, DeviceKind, DeviceReport, DeviceStatus, EngineState, FakeVoiceEngine,
    VoiceError, VoiceOutput, VoiceOutputKind, output_channel, test_security,
};
use secrecy::SecretString;
use tokio::time::Instant;

const TOKEN: &str = "device-a";
const WAIT: Duration = Duration::from_secs(5);

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn signed_in(server: &FakeServer) -> (Client, Arc<FakeVoiceEngine>, SessionId) {
    server.add_account(TOKEN, 7, "me");
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine.clone(), rx, ClientTimings::default(), || {}).unwrap();
    let h = client.handle();
    let sid = h
        .connect(ConnectParams {
            profile: "fake.example#7".into(),
            token: SecretString::from(TOKEN),
            connector: Arc::new(MemConnector::new(server.clone())),
            history: server.history(),
            dms: server.dms(),
            assets: server.assets(),
            warm: None,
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
        })
        .await
        .unwrap();
    let st = h.connection_state(sid).unwrap();
    until("connected", || {
        matches!(*st.borrow(), ConnectionState::Connected { .. })
    })
    .await;
    (client, engine, sid)
}

async fn emit(h: &ClientHandle, engine: &FakeVoiceEngine, sid: SessionId, kind: VoiceOutputKind) {
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("no call");
    };
    engine.emit(VoiceOutput { owner, kind }).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn the_live_connection_answers_a_ping_and_a_gone_session_does_not() {
    let server = FakeServer::new();
    let (client, _, sid) = signed_in(&server).await;
    let h = client.handle();
    assert_eq!(h.ping(sid, WAIT).await, Ok(true));
    // Two at once are both answered.
    assert_eq!(
        tokio::join!(h.ping(sid, WAIT), h.ping(sid, WAIT)),
        (Ok(true), Ok(true))
    );
    h.shutdown().await;
    assert_eq!(h.ping(sid, WAIT).await, Err(ClientError::NoSession));
}

#[tokio::test(start_paused = true)]
async fn trouble_in_the_call_is_recorded_and_the_report_names_nobody() {
    let server = FakeServer::new();
    let (client, engine, sid) = signed_in(&server).await;
    let h = client.handle();
    let events = Arc::new(EventLog::new(None));
    events.set_on(true);
    h.set_event_log(Arc::clone(&events));
    assert!(voice_state(&h).contains("\"call\": \"left\""));
    server.cut_all();
    until("a new connection", || server.auth_count() == 2).await;

    h.set_voice_security(sid, test_security(UserId::new(7).unwrap()))
        .unwrap();
    h.join_voice(sid, ChannelId::new(10).unwrap()).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    for kind in [
        VoiceOutputKind::State(EngineState::Connected { secured: true }),
        VoiceOutputKind::Device(DeviceReport {
            kind: DeviceKind::AudioInput,
            status: DeviceStatus::Missing,
        }),
        VoiceOutputKind::Error(VoiceError::Microphone),
    ] {
        emit(&h, &engine, sid, kind).await;
    }
    until("events", || events.lines().len() == 2).await;

    let app = AppFacts {
        version: "1.2.3",
        running_s: 60,
        memory_mib: None,
        system: System {
            version: "Ubuntu 24.04.3 LTS".into(),
            desktop: Some("ubuntu:GNOME".into()),
            window_system: Some("Wayland"),
        },
        drawing: Some(Drawing {
            scale: 1.25,
            card: Some(Card {
                name: "llvmpipe".into(),
                driver: "Mesa 25.2".into(),
                by_processor: true,
            }),
        }),
    };
    let saved = ProfileStore::new(None);
    saved
        .remember("fake.example", "fake.example", "me", None, 0)
        .unwrap();
    saved.set_epoch("fake.example", 2, 0);
    let tests = [StageResult {
        stage: TestStage::Server,
        status: StageStatus::Passed,
        detail: StageDetail::ServerReached,
    }];
    let text = report(&h, &app, &saved, &tests);
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["app"]["version"], "1.2.3");
    assert_eq!(v["system"]["version"], "Ubuntu 24.04.3 LTS");
    assert_eq!(v["system"]["desktop"], "ubuntu:GNOME");
    assert_eq!(v["system"]["window_system"], "Wayland");
    assert_eq!(v["drawing"]["scale"], 1.25);
    assert_eq!(v["drawing"]["card"]["name"], "llvmpipe");
    assert_eq!(v["drawing"]["card"]["by_processor"], true);
    let link = &v["servers"][0];
    assert_eq!(link["link"], "connected");
    assert_eq!(link["protocol_epoch"], 2);
    assert_eq!(link["last_lost_by"], "closed");
    assert_eq!((&link["attempts"], &link["lost"]), (&2.into(), &1.into()));
    assert_eq!(v["connection_test"][0]["detail"], "server_reached");
    assert_eq!(v["voice"]["call"], "secured");
    assert_eq!(v["events"][0]["code"], "voice.device");
    assert_eq!(v["events"][0]["now"], "missing");
    assert_eq!(v["events"][1]["what"], "microphone");
    assert!(
        !text.contains(TOKEN) && !text.contains("fake.example"),
        "{text}"
    );
    h.shutdown().await;
}
