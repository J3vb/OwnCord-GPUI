//! Push-to-talk: the key that opens and closes the microphone, and what the
//! call shows of it.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/pages/main-page/globalVoiceKeys.ts` and
//! `Client/src/features/settings/GlobalKeybinds.ts`.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::App;
use owncord_client::SettingGroup;
use owncord_client::settings::registry;
use owncord_client::types::TalkGate;
use owncord_viewmodel::Talk;

use super::VoiceKeys;

/// Where the push-to-talk gate goes; called on any thread, and must not
/// block.
pub(crate) type Gate = Box<dyn Fn(TalkGate) + std::marker::Send + Sync>;

/// The push-to-talk key and the gate it moves. The key's thread writes the
/// presses, the UI thread whether they count; the lock keeps the gate in
/// the order they came.
pub(super) struct TalkKey {
    state: Mutex<TalkKeyState>,
    gate: Gate,
}

impl TalkKey {
    pub(super) fn new(gate: Gate) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            gate,
        })
    }

    fn change(&self, change: impl FnOnce(&mut TalkKeyState)) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut state);
        let gate = match state.armed {
            None => TalkGate::Off,
            Some(_) if state.down => TalkGate::Held,
            Some(delay_ms) => TalkGate::Released { delay_ms },
        };
        if gate != state.told {
            if state.told == TalkGate::Held && gate != TalkGate::Off {
                state.releases += 1;
            }
            state.told = gate;
            (self.gate)(gate);
        }
    }

    pub(super) fn key(&self, down: bool) {
        self.change(|s| s.down = down);
    }

    pub(super) fn arm(&self, armed: Option<u16>) {
        self.change(|s| s.armed = armed);
    }

    /// Whether the gate is held open, and how often a release closed it.
    pub(super) fn now(&self) -> (bool, u64) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        (state.told == TalkGate::Held, state.releases)
    }
}

#[derive(Default)]
struct TalkKeyState {
    down: bool,
    /// Push-to-talk is in use, with its release delay; `None` leaves the
    /// microphone to the sensitivity.
    armed: Option<u16>,
    /// What the gate was last told.
    told: TalkGate,
    /// Counts the releases that closed the gate. The UI may see a press and
    /// its release only when both are over.
    releases: u64,
}

/// Shows the call whether push-to-talk keeps the microphone closed.
fn set_talk(talk: Talk, cx: &mut App) {
    let voice = cx.global::<VoiceKeys>().models.read(cx).voice.clone();
    voice.update(cx, |v, cx| {
        if v.set_talk(talk) {
            cx.notify();
        }
    });
}

/// Follows the gate: open at once, closed when the delay of the last release
/// is over, never before the microphone itself.
pub(super) fn show_talk(cx: &mut App) {
    let keys = cx.global_mut::<VoiceKeys>();
    let (held, releases) = keys.talk.now();
    let again = std::mem::replace(&mut keys.released, releases) != releases;
    if !keys.armed || held {
        let talk = if keys.armed { Talk::Open } else { Talk::Off };
        keys.closing = None;
        return set_talk(talk, cx);
    }
    if keys.closing.is_some() && !again {
        return;
    }
    let delay = keys.settings.group(SettingGroup::Voice);
    let delay = u64::try_from(delay.int(registry::PUSH_TO_TALK_RELEASE_MS)).unwrap_or(0);
    // Only a release waits.
    if delay == 0 || !again {
        return set_talk(Talk::Closed, cx);
    }
    set_talk(Talk::Open, cx);
    let closing = cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(delay))
            .await;
        cx.update(|cx| {
            // The task that runs this: dropped last.
            let spent = cx.global_mut::<VoiceKeys>().closing.take();
            set_talk(Talk::Closed, cx);
            drop(spent);
        });
    });
    cx.global_mut::<VoiceKeys>().closing = Some(closing);
}
