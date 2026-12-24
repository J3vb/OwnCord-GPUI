//! The end of a device in a scenario: if it is still connected, it shows what
//! a fresh sign-in of its account shows ([`owncord_testserver::same`]).

use std::sync::Arc;
use std::time::Duration;

use owncord_client::SignInStep;
use owncord_core::{ConnectionState, DeltaView, HistoryEdge, VisiblePanes, WindowKey};
use owncord_proto::ChannelId;
use owncord_testserver::same;
use owncord_transport::Transport;
use tokio::time::Instant;

use super::{Device, PASSWORD};

/// How long the two have to agree: hints about new messages and marks come
/// up to a second or two after what they tell of.
const AGREE: Duration = Duration::from_secs(20);

/// How a device signed in, to do it once more.
#[derive(Clone)]
pub struct Seat {
    pub t: Arc<Transport>,
    pub username: String,
    pub channel: ChannelId,
}

impl Device {
    /// Signs in anew and waits until both devices show the same. An account
    /// that needs a code is left out: each code is good for one sign-in.
    pub(super) async fn shows_what_a_fresh_sign_in_shows(&mut self) {
        let Some(seat) = self.seat.clone().filter(|_| self.is_signed_in()) else {
            return;
        };
        let signed_in =
            owncord_client::sign_in(seat.t.clone(), seat.username.clone(), PASSWORD.into())
                .await
                .unwrap();
        let SignInStep::SignedIn(signed_in) = signed_in else {
            return;
        };
        self.h().navigate(panes(self, seat.channel, true));
        let mut fresh = Device::new("a fresh sign-in");
        // Nobody looks at it, so it reads nothing.
        fresh
            .open(seat.t.clone(), signed_in.token, seat.channel, false)
            .await;
        let end = Instant::now() + AGREE;
        loop {
            let wrong = differences(self, &mut fresh, seat.channel);
            if wrong.is_empty() {
                break;
            }
            let (name, wrong) = (self.name, wrong.join("\n"));
            assert!(
                Instant::now() < end,
                "{name}: not as a fresh sign-in\n{wrong}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        fresh.stop().await;
    }

    /// Whether the session is there and connected.
    fn is_signed_in(&self) -> bool {
        let state = self.sid.map(|sid| self.h().connection_state(sid));
        state.is_some_and(|s| {
            s.is_ok_and(|s| matches!(*s.borrow(), ConnectionState::Connected { .. }))
        })
    }
}

/// The main pane at the end of `channel`.
pub fn panes(device: &Device, channel: ChannelId, focused: bool) -> VisiblePanes {
    VisiblePanes {
        session_id: device.sid,
        main_channel: Some(channel),
        window_focused: focused,
        main_at_bottom: true,
        ..VisiblePanes::default()
    }
}

fn differences(stayed: &mut Device, fresh: &mut Device, channel: ChannelId) -> Vec<String> {
    stayed.pump();
    fresh.pump();
    let (a, b) = (&stayed.view, &fresh.view);
    let mut wrong = same::lists(a, b);
    if !has_read(b, channel) {
        wrong.push("the messages are not read yet".to_owned());
    }
    wrong.extend(same::unread(a, b, |_| false));
    wrong.extend(same::messages(a, b, channel));
    wrong.extend(same::threads(a, b, channel));
    wrong
}

/// Whether the messages of `channel` arrived, if it is still there and open:
/// one that waits for the viewer's consent asks for none.
fn has_read(view: &DeltaView, channel: ChannelId) -> bool {
    let edges = view.history.get(&WindowKey(channel));
    let done = |(older, newer)| ![older, newer].contains(&HistoryEdge::Loading);
    let mut open = (view.channels.iter()).filter(|c| !c.nsfw || c.nsfw_acknowledged);
    edges.is_some_and(|edges| done(*edges)) || !open.any(|c| c.id == channel)
}
