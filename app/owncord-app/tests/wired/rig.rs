//! The app's actions over a running client: its session `here` is signed in
//! to a fake server, after another one, so that a call for the first or only
//! session is seen to go wrong.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use feat_chat::ChatActions;
use feat_forums::ForumActions;
use feat_profiles::ProfileActions;
use feat_settings::SettingsActions;
use feat_voice_ui::CallActions;
use gpui::{App, AppContext as _, Entity, Subscription, Task, TestAppContext};
use owncord_app::actions::call::ClientCall;
use owncord_app::actions::chat::ClientChat;
use owncord_app::actions::connect::ClientConnect;
use owncord_app::actions::forums::ClientForums;
use owncord_app::actions::moderation::ClientModeration;
use owncord_app::actions::settings::ClientSettings;
use owncord_app::process::logging::Logs;
use owncord_bridge::{RuntimeSlot, Tokio, Wake};
use owncord_client::persistence::Persistence;
use owncord_client::profiles::ProfileStore;
use owncord_client::test_support::{
    FakeVoiceEngine, SlowAccount, VoiceDirective, local_sign_in, local_transport, output_channel,
    test_security,
};
use owncord_client::types::{ChannelId, ConnectionState, SecretString, SessionId, UserId};
use owncord_client::warm::WarmFile;
use owncord_client::{AppPaths, Client, ClientHandle, ClientTimings, ConnectParams};
use owncord_testserver::{FakeServer, MemConnector};
use owncord_viewmodel::{Right, TimeZone, ViewModels, start_pump};
use serde_json::{Value, json};

use crate::rest::{Asked, Rest};

/// How far time goes on between two looks.
const STEP: Duration = Duration::from_millis(2);
pub const TOKEN: &str = "device-a";
/// The user signed in: the fake server's one moderator, above its members 1
/// to 9.
pub const ME: i64 = 10;
/// Their name in the fake server's member list.
pub const NAME: &str = "user10";

pub fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

pub fn uid(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

/// The next sign-in at `server` gets a role with just `rights`.
pub fn grant(server: &FakeServer, rights: Right) {
    let role = |id: i64, name: &str, rights: u64| {
        json!({"id": id, "name": name, "color": null, "permissions": rights,
            "position": id, "is_default": id == 1, "hoist": false})
    };
    let roles = [role(2, "Moderator", rights.bits()), role(1, "Member", 0)];
    server.script(|s| s.ready_patches.push_back(json!({"roles": roles})));
}

pub struct Rig {
    pub cx: TestAppContext,
    /// The server of `here`: its socket and in-memory routes, and what is
    /// asked of it over HTTP.
    pub server: FakeServer,
    pub rest: Rest,
    pub here: SessionId,
    pub engine: Arc<FakeVoiceEngine>,
    pub client: ClientHandle,
    pub models: Entity<ViewModels>,
    pub profiles: Arc<ProfileStore>,
    pub connect: ClientConnect,
    pub chat: Rc<dyn ChatActions>,
    pub people: Rc<dyn ProfileActions>,
    pub forums: Rc<dyn ForumActions>,
    pub call: Rc<dyn CallActions>,
    pub mods: Rc<ClientModeration>,
    pub settings: Rc<dyn SettingsActions>,
    /// The app's log, its folder being the account's.
    pub logs: Logs,
    runtime: tokio::runtime::Handle,
    _watch: (Task<()>, Subscription),
    _client: Client,
    _folder: Folder,
}

/// A folder for one test's account.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "oc-wired-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        Self(std::env::temp_dir().join(name))
    }
}

impl Drop for Folder {
    #[expect(clippy::disallowed_methods, reason = "removes what the test wrote")]
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Rig {
    /// With `prepare` done to the server before anybody signs in.
    pub fn new(cx: &TestAppContext, prepare: impl FnOnce(&FakeServer)) -> Self {
        // Real runtime threads wake test tasks: allowed once parking is.
        cx.executor().allow_parking();
        let slot = RuntimeSlot::build().unwrap();
        let runtime = slot.handle().unwrap();
        let wake = Arc::new(Wake::new());
        let woken = Arc::clone(&wake);
        let (tx, outputs) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let running = {
            let _enter = runtime.enter();
            let timings = ClientTimings::default();
            Client::start(engine.clone(), outputs, timings, move || woken.wake()).unwrap()
        };
        let client = running.handle();
        let persistence = Persistence::in_memory();
        client.set_peer_pins(Arc::clone(&persistence.peer_pins));
        cx.update(|cx| Tokio::init(cx, slot));
        let (server, other) = (FakeServer::new(), FakeServer::new());
        for server in [&server, &other] {
            server.populate(0, 10);
            server.add_account(TOKEN, ME, NAME);
        }
        prepare(&server);
        let rest = on(&runtime, Rest::start());
        let folder = Folder::new();
        let _ = connect(&runtime, &client, &other, None);
        let here = connect(&runtime, &client, &server, Some((&rest, &folder)));
        client
            .set_voice_security(here, test_security(uid(ME)))
            .unwrap();

        let (models, watch) = models(cx, &client, wake, here);
        let weak = models.downgrade();
        let profiles = Arc::new(ProfileStore::new(None));
        let steps = Arc::new(local_sign_in(Arc::clone(&persistence.pins)));
        let connect = ClientConnect::with_steps(client.clone(), steps, Arc::clone(&profiles));
        let chat = ClientChat {
            client: client.clone(),
            connect: connect.clone(),
            models: weak.clone(),
        };
        let mut logs = Logs::default();
        logs.dir = Some(folder.0.clone());
        let settings = ClientSettings {
            client: client.clone(),
            connect: connect.clone(),
            models: weak.clone(),
            logs: logs.clone(),
        };
        let rig = Self {
            cx: cx.clone(),
            server,
            rest,
            here,
            engine,
            models,
            profiles,
            people: Rc::new(chat.clone()),
            forums: Rc::new(ClientForums {
                client: client.clone(),
                chat: chat.clone(),
            }),
            call: Rc::new(ClientCall {
                client: client.clone(),
                chat: chat.clone(),
            }),
            mods: ClientModeration::over(&client, weak.clone()),
            settings: Rc::new(settings),
            logs,
            chat: Rc::new(chat),
            connect,
            client,
            runtime,
            _watch: watch,
            _client: running,
            _folder: folder,
        };
        rig.wait("the members", || {
            let known = |cx: &App| rig.models.read(cx).username(here, uid(ME), cx).is_some();
            rig.cx.read(known)
        });
        rig
    }

    /// Runs the app until `done`.
    #[track_caller]
    pub fn wait(&self, what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            self.cx.run_until_parked();
            if done() {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            owncord_testutil::nap(STEP);
            // The app's timers, as the pump's, run on the test's clock.
            self.cx.executor().advance_clock(STEP);
        }
    }

    /// What `ask` answers.
    #[track_caller]
    pub fn answer<T: 'static>(&self, ask: impl FnOnce(&mut App) -> Task<T>) -> T {
        let got = Rc::new(RefCell::new(None));
        let (task, put) = (self.cx.update(ask), Rc::clone(&got));
        let _waiting = (self.cx.foreground_executor())
            .spawn(async move { *put.borrow_mut() = Some(task.await) });
        self.wait("an answer", || got.borrow().is_some());
        got.take().unwrap()
    }

    /// What `work` gives on the client's runtime.
    pub fn on_client<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> T {
        on(&self.runtime, work)
    }

    /// `act` sends the server one frame `kind` with every key of `with`.
    #[track_caller]
    pub fn sends<T>(&self, kind: &str, with: &Value, act: impl FnOnce(&mut App) -> T) {
        let before = self.server.client_frames(kind).len();
        // A dropped task cancels what it asked for.
        let _kept = self.cx.update(act);
        self.wait(kind, || self.server.client_frames(kind).len() > before);
        let frame = self.server.client_frames(kind).pop().unwrap();
        let sent = &frame["payload"];
        for (key, value) in with.as_object().unwrap() {
            assert_eq!(&sent[key], value, "{key} of {sent}");
        }
        assert_eq!(self.server.client_frames(kind).len(), before + 1);
    }

    /// `act` asks the server `line` over HTTP with `body` (`null` for none).
    #[track_caller]
    pub fn asks<T>(&self, line: &str, body: &Value, act: impl FnOnce(&mut App) -> T) {
        self.asks_after(line, body, || self.cx.update(act));
    }

    /// As [`Self::asks`], for an `act` outside the app, such as a click.
    #[track_caller]
    pub fn asks_after<T>(&self, line: &str, body: &Value, act: impl FnOnce() -> T) {
        let before = self.rest.asked().len();
        let _kept = act();
        let new = || self.rest.asked().split_off(before);
        self.wait(line, || !new().is_empty());
        let one = Asked {
            line: line.to_owned(),
            body: body.clone(),
        };
        assert_eq!(new(), [one]);
    }

    /// `act` hands the voice engine a directive that `is` accepts.
    #[track_caller]
    pub fn directs<T>(
        &self,
        what: &str,
        act: impl FnOnce(&mut App) -> T,
        is: impl Fn(&VoiceDirective) -> bool,
    ) {
        let before = self.engine.directives().len();
        let _kept = self.cx.update(act);
        self.wait(what, || {
            self.engine.directives().iter().skip(before).any(&is)
        });
    }
}

#[track_caller]
fn on<T: Send + 'static>(
    runtime: &tokio::runtime::Handle,
    work: impl Future<Output = T> + Send + 'static,
) -> T {
    let (tx, rx) = sync_channel(1);
    runtime.spawn(async move { tx.send(work.await).ok() });
    rx.recv_timeout(Duration::from_secs(20)).unwrap()
}

/// Signs in to `server`; with its HTTP side and the account's folder.
fn connect(
    runtime: &tokio::runtime::Handle,
    client: &ClientHandle,
    server: &FakeServer,
    with: Option<(&Rest, &Folder)>,
) -> SessionId {
    let mut params = ConnectParams::over_connector(
        format!("fake/{}", with.map_or(0, |(rest, _)| rest.port)),
        Arc::new(MemConnector::new(server.clone())),
        server.history_for(ME),
        SecretString::from(TOKEN),
    );
    params.dms = server.dms_for(ME);
    params.assets = server.assets();
    params.search = server.search();
    params.profile_source = server.profile();
    params.privacy_source = server.privacy();
    params.channels_source = server.channel_routes();
    params.uploads = server.uploads();
    if let Some((rest, folder)) = with {
        params.media = Some(local_transport(rest.port).unwrap());
        let host = "chat.example";
        let mut account = SlowAccount::new(Duration::ZERO, uid(ME), host).data();
        let paths = AppPaths::from_root(&folder.0);
        let (warm, dirs) = WarmFile::for_account(&paths, host, uid(ME)).unwrap();
        (account.warm, account.dirs) = (Some(warm), dirs);
        params.account = Some(account);
    }
    let client = client.clone();
    on(runtime, async move {
        let session = client.connect(params).await.unwrap();
        let mut state = client.connection_state(session).unwrap();
        let connected = |s: &ConnectionState| matches!(s, ConnectionState::Connected { .. });
        state.wait_for(connected).await.unwrap();
        session
    })
}

/// The view models with `here` on screen, following the client.
fn models(
    cx: &TestAppContext,
    client: &ClientHandle,
    wake: Arc<Wake>,
    here: SessionId,
) -> (Entity<ViewModels>, (Task<()>, Subscription)) {
    let ack = client.clone();
    cx.update(|cx| {
        let models = cx.new(|cx| {
            let ended = Rc::new(move |s| ack.ack_session_ended(s));
            ViewModels::new(cx, TimeZone::UTC, ended)
        });
        let m = models.read(cx);
        let (navigator, servers) = (m.navigator.clone(), m.servers.clone());
        let client = client.clone();
        let deltas = client.deltas();
        let publish = cx.observe(&navigator, move |n, cx| {
            if let Some(panes) = n.update(cx, |n, _| n.take_publish()) {
                client.navigate(panes);
            }
        });
        servers.update(cx, |s, cx| {
            s.signed_in("chat.example:8443", "Chat", here);
            s.set_user(here, uid(ME));
            cx.notify();
        });
        navigator.update(cx, |n, cx| {
            n.open_server(here);
            cx.notify();
        });
        let pump = start_pump(&models, deltas, wake, |_| {}, cx);
        (models, (pump, publish))
    })
}
