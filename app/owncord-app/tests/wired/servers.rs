//! Signing in, and the four ways away from a server: "Close" keeps it saved,
//! "Remove" does not, "Log out" ends the sign-in too.

use std::rc::Rc;
use std::sync::Arc;

use feat_chat::ChatActions;
use feat_connect::{BackendStep, ConnectBackend as _, RecoverForm, SignInRequest};
use gpui::{App, TestAppContext};
use owncord_app::actions::chat::ClientChat;
use owncord_app::actions::connect::ClientConnect;
use owncord_client::ConnectParams;
use owncord_client::test_support::local_sign_in;
use owncord_client::types::{ConnectionState, SecretString, SessionId};
use owncord_testserver::TlsFake;
use serde_json::{Value, json};

use crate::rig::{ME, Rig, TOKEN};

const LOG_IN: &str = "POST /api/v1/auth/login";
const LOG_OUT: &str = "POST /api/v1/auth/logout";

impl Rig {
    fn address(&self) -> String {
        format!("http://127.0.0.1:{}", self.rest.port)
    }

    /// The server lets `route` in.
    fn lets_in(&self, route: &str) {
        let user = json!({"id": ME, "username": "me"});
        let reply = json!({"token": "device-b", "user": user});
        self.rest.answer(route, 200, reply);
    }

    /// Signs in to the HTTP server through the sign-in screen's backend; its
    /// tab is open after this.
    pub fn sign_in(&self) -> SessionId {
        self.lets_in(LOG_IN);
        let request = SignInRequest {
            address: self.address(),
            username: "me".into(),
            password: SecretString::from("password"),
            use_saved: false,
            remember: false,
            auto_login: false,
        };
        let step = self.answer(|cx| self.connect.sign_in(request, cx));
        let Ok(BackendStep::Connected(info)) = step else {
            panic!("not signed in");
        };
        let servers = self.cx.read(|cx| self.models.read(cx).servers.clone());
        self.cx.update(|cx| {
            servers.update(cx, |s, _| s.signed_in(&info.server, "B", info.session));
        });
        info.session
    }

    fn has_tab(&self, session: SessionId) -> bool {
        self.cx
            .read(|cx| self.models.read(cx).server_key(session, cx).is_some())
    }
}

#[gpui::test]
fn each_way_away_from_a_server_does_what_it_says(cx: &mut TestAppContext) {
    type Way = fn(&Rig, SessionId, &mut App);
    let ways: [(&str, Way, usize, usize); 4] = [
        ("close", |r, s, cx| r.chat.close_server(s, cx), 1, 0),
        ("remove", |r, s, cx| r.chat.remove_server(s, cx), 0, 1),
        ("log out", |r, s, cx| r.chat.log_out(s, cx), 1, 1),
        ("settings", |r, s, cx| r.settings.log_out(s, cx), 1, 1),
    ];
    for (name, way, saved, log_outs) in ways {
        let rig = Rig::new(cx, |_| {});
        let session = rig.sign_in();
        assert_eq!(rig.chat.saved_servers().len(), 1, "{name}");
        rig.cx.update(|cx| way(&rig, session, cx));
        assert!(!rig.has_tab(session), "{name}");
        rig.wait(name, || !rig.client.has_session(session));
        rig.wait(name, || rig.rest.bodies(LOG_OUT).len() == log_outs);
        assert_eq!(rig.chat.saved_servers().len(), saved, "{name}");
        assert!(rig.has_tab(rig.here) && rig.client.has_session(rig.here));
    }
}

/// The recovery secret and the new password go out under their own names.
#[gpui::test]
fn a_recovery_sends_the_secret_and_the_new_password(cx: &mut TestAppContext) {
    const RECOVER: &str = "POST /api/v1/auth/recover";
    let rig = Rig::new(cx, |_| {});
    rig.lets_in(RECOVER);
    let form = RecoverForm {
        address: rig.address(),
        username: "me".into(),
        secret: SecretString::from("from the kit"),
        new_password: SecretString::from("chosen now"),
        keep: Default::default(),
    };
    let step = rig.answer(|cx| rig.connect.recover(form, cx));
    assert!(matches!(step, Ok(BackendStep::Connected(_))));
    let sent = json!({"username": "me", "kit_secret": "from the kit",
        "new_password": "chosen now"});
    assert_eq!(rig.rest.bodies(RECOVER), [sent]);
}

/// The account page asks as the user signed in.
#[gpui::test]
fn the_account_is_the_sessions_own(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let session = rig.sign_in();
    let settings = &rig.settings;
    let of = |s| rig.cx.update(|cx| settings.account(s, cx));
    assert!(of(rig.here).is_none(), "not signed in through the backend");
    let account = of(session).unwrap();
    const DEVICES: &str = "GET /api/v1/users/me/sessions";
    let _reading = rig
        .cx
        .update(|cx| settings.run(Box::pin(async move { drop(account.devices().await) }), cx));
    rig.wait("the devices", || rig.rest.bodies(DEVICES) == [Value::Null]);
}

/// A server with another certificate than before waits; accepted, it goes on.
#[gpui::test]
fn an_accepted_certificate_lets_the_session_on(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let server = rig.server.clone();
    let tls = rig.on_client(async move { TlsFake::start(server).await.unwrap() });
    let before: String = tls.fingerprint().chars().rev().collect();
    let (transport, pins) = tls.transport(&before).unwrap();
    let steps = Arc::new(local_sign_in(pins));
    let connect = ClientConnect::with_steps(rig.client.clone(), steps, rig.profiles.clone());
    let chat = ClientChat {
        client: rig.client.clone(),
        connect,
        models: rig.models.downgrade(),
    };
    let chat: Rc<dyn ChatActions> = Rc::new(chat);
    let params = ConnectParams::over_transport("tls".into(), transport, TOKEN.into());
    let client = rig.client.clone();
    let session = rig.on_client(async move { client.connect(params).await.unwrap() });
    let state = rig.client.connection_state(session).unwrap();
    let mut asked = None;
    rig.wait("the question", || {
        if let ConnectionState::Paused(pending) = &*state.borrow() {
            asked = Some(pending.clone());
        }
        asked.is_some()
    });
    let pending = asked.unwrap();
    rig.cx
        .update(|cx| chat.trust_certificate(session, pending, cx));
    rig.wait("the connection", || {
        matches!(*state.borrow(), ConnectionState::Connected { .. })
    });
}
