//! A channel opened after it missed messages opens at the first of them, and
//! nothing in it is read before the reader saw it: the client against the
//! fake server, with the message window and the visit the chat view uses.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: the test drives its own paused runtime"
)]

use std::sync::Arc;
use std::time::Duration;

use owncord_client::types::{
    ChannelId, ConnectionState, DeltaKind, MessageId, MessageKey, SecretString, SessionId,
    UnreadRow, VisiblePanes, WindowKey,
};
use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams};
use owncord_testserver::{FakeServer, MemConnector};
use owncord_viewmodel::{MessageWindow, OpenAt, TimeZone, Visit};
use owncord_voice::UnavailableEngine;
use serde_json::json;
use tokio::time::Instant;

const TOKEN: &str = "device-a";

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

struct Rig {
    server: FakeServer,
    conn: MemConnector,
    client: ClientHandle,
    session: SessionId,
    /// #general as the chat view holds it, on screen or not.
    window: MessageWindow,
    counters: UnreadRow,
    /// Its visit, while it is open.
    visit: Option<Visit>,
    opened: Option<OpenAt>,
}

impl Rig {
    fn show(&self, channel: i64, at_bottom: bool) {
        self.client.navigate(VisiblePanes {
            session_id: Some(self.session),
            main_channel: Some(ch(channel)),
            window_focused: true,
            main_at_bottom: at_bottom,
            ..VisiblePanes::default()
        });
    }

    /// Takes what the session told, as the chat view does.
    fn take(&mut self) {
        for group in self.client.deltas().take_all() {
            for d in &group.deltas {
                self.window.apply(d);
                if let DeltaKind::UnreadChanged { channel, unread } = &d.kind
                    && *channel == self.window.key().0
                {
                    self.counters = *unread;
                }
            }
            if let Some(v) = &mut self.visit {
                v.counters(self.counters);
                self.opened = self.opened.or(v.follow(&self.window, None));
            }
        }
    }

    async fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            self.take();
            if done(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn online(&self) -> bool {
        let state = self.client.connection_state(self.session).unwrap();
        let state = state.borrow();
        matches!(*state, ConnectionState::Connected { .. })
    }

    fn ids(&self) -> Vec<i64> {
        let rows = self.window.rows().iter();
        rows.filter_map(|r| r.row.server_id().map(MessageId::get))
            .collect()
    }

    /// The marks sent for #general.
    fn marks(&self) -> Vec<i64> {
        let marks = self.server.client_frames("mark_read");
        (marks.iter().map(|m| &m["payload"]))
            .filter(|m| m["channel_id"] == 1)
            .map(|m| m["message_id"].as_i64().unwrap())
            .collect()
    }
}

async fn rig(held: i64) -> (Client, Rig) {
    let server = FakeServer::new();
    server.add_account(TOKEN, 7, "me");
    for n in 0..held {
        server.post(1, 2, &format!("{n}"));
    }
    let (engine, outputs) = UnavailableEngine::start();
    let started = Client::start(engine, outputs, ClientTimings::default(), || {}).unwrap();
    let client = started.handle();
    let conn = MemConnector::new(server.clone());
    let params = ConnectParams::over_connector(
        format!("fake/{TOKEN}"),
        Arc::new(conn.clone()),
        server.history(),
        SecretString::from(TOKEN),
    );
    let session = client.connect(params).await.unwrap();
    let mut rig = Rig {
        server,
        conn,
        client,
        session,
        window: MessageWindow::new(WindowKey(ch(1)), TimeZone::UTC),
        counters: UnreadRow::default(),
        visit: None,
        opened: None,
    };
    rig.until("connected", Rig::online).await;
    (started, rig)
}

/// #general was read to its end and left. It missed messages while another
/// channel went on, then the connection dropped and came back with one more:
/// #general opens at the first missed message, not at the replayed one, and
/// reading it to the end marks it read only then.
#[test]
fn a_channel_opens_at_the_first_message_it_missed() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    runtime.block_on(async {
        let (client, mut rig) = rig(3).await;
        rig.show(1, true);
        rig.until("read to its end", |r| !r.marks().is_empty())
            .await;
        assert_eq!(rig.ids().len(), 3);
        rig.show(2, true);
        tokio::time::sleep(Duration::from_secs(5)).await;

        let missed: Vec<i64> = (0..50).map(|_| rig.server.post(1, 2, "missed")).collect();
        for id in &missed {
            rig.server.inject_to(
                TOKEN,
                &json!({"type": "channel_activity", "payload": {"channels": [
                    {"channel_id": 1, "message_id": id, "author_id": 2,
                     "mentions_you": false, "mentions_everyone": false}]}})
                .to_string(),
            );
        }
        rig.server.post(2, 2, "elsewhere");
        tokio::time::sleep(Duration::from_secs(1)).await;
        rig.conn.fail_next_dials(1);
        rig.server.cut_all();
        rig.until("offline", |r| !r.online()).await;
        let last = rig.server.post(1, 2, "while away");
        rig.until("back", Rig::online).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        rig.take();
        let marks = rig.marks().len();

        rig.visit = Some(Visit::new());
        rig.show(1, false);
        rig.until("open", |r| r.opened.is_some()).await;
        let first = MessageKey::Server(MessageId::new(missed[0]).unwrap());
        assert_eq!(rig.opened, Some(OpenAt::Line(first)));
        assert_eq!(rig.visit.as_ref().unwrap().bar().unwrap().count, 51);
        assert_eq!(rig.marks().len(), marks, "read before it was shown");
        rig.show(1, true);
        rig.until("read", |r| r.marks().last() == Some(&last)).await;
        drop(client);
    });
}
