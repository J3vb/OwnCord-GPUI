//! Auto-idle wiring (the current client's `lib/presence/autoIdle.ts`): a
//! poll of the system idle time every [`IDLE_POLL`] and every keystroke in
//! our windows feed an [`AwayWatch`]; its answer goes to every session,
//! which owns the status rules (only an Online becomes an automatic Idle,
//! and only that Idle becomes Online again).
//!
//! Talking in a call counts as activity too, with hands off the keyboard.
//! Mouse input in our windows is seen through the OS idle time (within one
//! poll); keystrokes and a sent message bring the user back at once.

use std::time::Instant;

use gpui::{App, Global, Subscription, Task};
use owncord_bridge::spawn_tokio;
use owncord_client::ClientHandle;
use owncord_client::platform::{AwayWatch, IDLE_POLL, system_idle};
use owncord_client::voice::CallStatus;

/// The app's away state.
pub struct Away(pub AwayWatch);

impl Global for Away {}

/// Activity the OS cannot see (a sent message): keeps the user present and
/// brings them back from away at once.
pub fn note_activity(client: &ClientHandle, cx: &mut App) {
    if !cx.has_global::<Away>() {
        return;
    }
    if let Some(back) = cx.global_mut::<Away>().0.activity(Instant::now()) {
        client.set_away(back);
    }
}

/// Whether the user speaks in their call now.
fn speaking(status: &CallStatus) -> bool {
    matches!(status, CallStatus::Held { media, .. } if media.own_speaking)
}

/// Starts the poll, the keystroke watch and the watch of the user's own
/// voice. Keep them for the app's life.
pub fn start(client: ClientHandle, cx: &mut App) -> ([Task<()>; 2], Subscription) {
    cx.set_global(Away(AwayWatch::new(Instant::now())));
    let keys = {
        let client = client.clone();
        cx.observe_keystrokes(move |_, _, cx| {
            if let Some(back) = cx.global_mut::<Away>().0.input(Instant::now()) {
                client.set_away(back);
            }
        })
    };
    let voice = {
        let client = client.clone();
        let mut call = client.call_status();
        cx.spawn(async move |cx| {
            let mut spoke = false;
            while call.changed().await.is_ok() {
                let speaks = speaking(&call.borrow_and_update());
                // Both when it starts and when it ends.
                if speaks != spoke {
                    spoke = speaks;
                    cx.update(|cx| note_activity(&client, cx));
                }
            }
        })
    };
    let call = client.call_status();
    let poll = cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(IDLE_POLL).await;
            let read = cx.update(|cx| spawn_tokio(cx, system_idle()));
            let idle = read.await.ok().flatten();
            if speaking(&call.borrow()) {
                cx.update(|cx| note_activity(&client, cx));
            }
            let away = cx.update(|cx| cx.global_mut::<Away>().0.poll(Instant::now(), idle));
            client.set_away(away);
        }
    });
    ([poll, voice], keys)
}
