//! What the app follows from its start on: the event log switch, the
//! servers' faces, the panes shown and each session's connection.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{App, Entity, Task};
use owncord_client::event_log::{Event, EventLog, Link};
use owncord_client::settings::registry as setting;
use owncord_client::types::{ConnectionState, SessionId};
use owncord_client::{ClientHandle, SettingGroup, SettingsStore};
use owncord_services::follow_settings;
use owncord_viewmodel::ViewModels;

use crate::actions::connect::ClientConnect;

/// Follows `logs.events` in `store` while the returned task lives: off stops
/// the event log and deletes it.
pub(super) fn follow_event_switch(
    store: &SettingsStore,
    events: Arc<EventLog>,
    cx: &mut App,
) -> Task<()> {
    follow_settings(store, SettingGroup::Logs, cx, move |values, _| {
        events.set_on(values.bool(setting::EVENT_LOG));
    })
}

/// Asks each server signed in to for its name and icon, once a session.
pub(super) fn ask_faces(
    connect: &ClientConnect,
    servers: &Entity<owncord_viewmodel::ServerList>,
    cx: &mut App,
) {
    let connect = connect.clone();
    let mut asked: HashSet<SessionId> = HashSet::new();
    cx.observe(servers, move |list, cx| {
        let new: Vec<String> = list
            .read(cx)
            .entries()
            .iter()
            .filter(|e| e.session.is_some_and(|s| asked.insert(s)))
            .map(|e| e.key.to_string())
            .collect();
        for key in new {
            connect.ask_face(&key, cx);
        }
    })
    .detach();
}

/// Publishes `VisiblePanes` on every navigator change (latest wins) and
/// follows the connection state of each signed-in session.
pub(super) fn publish_navigation(
    models: &Entity<ViewModels>,
    client: &ClientHandle,
    cx: &mut App,
) -> Vec<gpui::Subscription> {
    let m = models.read(cx);
    let (navigator, servers) = (m.navigator.clone(), m.servers.clone());
    let nav_client = client.clone();
    let shown = models.downgrade();
    let publish = cx.observe(&navigator, move |n, cx| {
        // A chat hidden beside a call is not being read.
        shown.update(cx, |m, cx| m.refresh_chat_shown(cx)).ok();
        if let Some(panes) = n.update(cx, |n, _| n.take_publish()) {
            nav_client.navigate(panes);
        }
    });
    // What watches each session's connection.
    let mut watched: HashMap<SessionId, [Option<Task<()>>; 2]> = HashMap::new();
    let watch_client = client.clone();
    let follow = cx.observe(&servers, move |list, cx| {
        let sessions: Vec<SessionId> = list
            .read(cx)
            .entries()
            .iter()
            .filter_map(|e| e.session)
            .collect();
        for s in sessions {
            watched.entry(s).or_insert_with(|| {
                [
                    watch_state(&watch_client, s, list.clone(), cx),
                    watch_filter(&watch_client, s, list.clone(), cx),
                ]
            });
        }
    });
    vec![publish, follow]
}

/// Writes a session's connection changes into the logs.
struct LinkNotes {
    events: Arc<EventLog>,
    session: u64,
    last: Option<Link>,
}

impl LinkNotes {
    fn new(events: Arc<EventLog>, session: SessionId) -> Self {
        Self {
            events,
            session: session.get(),
            last: None,
        }
    }

    fn note(&mut self, state: &ConnectionState) {
        let link = Link::of(state);
        if self.last.replace(link) != Some(link) {
            let session = self.session;
            tracing::info!(session, ?link, "server connection");
            self.events.record(Event::Server { session, link });
        }
    }
}

/// Follows the connection of `session`, from its state now on.
fn watch_state(
    client: &ClientHandle,
    session: SessionId,
    servers: Entity<owncord_viewmodel::ServerList>,
    cx: &mut App,
) -> Option<Task<()>> {
    let mut rx = client.connection_state(session).ok()?;
    let mut noted = LinkNotes::new(client.event_log(), session);
    let mut show = move |state: ConnectionState, cx: &mut App| {
        noted.note(&state);
        servers.update(cx, |s, cx| {
            if s.set_state(session, &state) {
                cx.notify();
            }
        });
    };
    let now = rx.borrow_and_update().clone();
    show(now, cx);
    Some(owncord_bridge::follow(rx, cx, show))
}

/// Follows whether a filter answers instead of `session`'s server.
fn watch_filter(
    client: &ClientHandle,
    session: SessionId,
    servers: Entity<owncord_viewmodel::ServerList>,
    cx: &mut App,
) -> Option<Task<()>> {
    let mut rx = client.filtered(session)?;
    // One may answer already.
    rx.mark_changed();
    Some(owncord_bridge::follow(rx, cx, move |on, cx| {
        servers.update(cx, |s, cx| {
            if s.set_filtered(session, on) {
                cx.notify();
            }
        });
    }))
}
