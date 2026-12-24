//! The operating system's side of the shortcuts, which sees the keys while
//! another app is in front.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/pages/main-page/globalVoiceKeys.ts` and
//! `Client/src/features/settings/GlobalKeybinds.ts`.

use std::sync::Arc;

use gpui::{App, Task};
use owncord_client::SettingGroup;
use owncord_client::platform::APP_ID;
use owncord_client::platform::global_keys::{
    Backend, GlobalKeys, Held, KeyEvent, KeysStatus, ShortcutNames, Watched,
};
use owncord_client::settings::registry;
use owncord_ui::{Key, Text};
use tokio::sync::mpsc;

use super::page::AppVoiceKeys;
use super::talk::show_talk;
use super::{Toggle, VoiceKeys, arm, show_held, toggle};

/// Presses waiting for the UI thread; the toggle budget is two a second.
const PRESSES: usize = 8;

/// Adds the operating system's side: the shortcuts work while another app
/// is in front. Call it inside the tokio runtime, after [`start`]; keep the
/// task for the app's life.
pub fn start_global(cx: &mut App) -> Task<()> {
    let (tx, mut presses) = mpsc::channel(PRESSES);
    let name = |key| Text::new(key).resolve().to_string();
    let names = ShortcutNames {
        push_to_talk: name(Key::PushToTalk),
        mute: name(Key::Mute),
        deafen: name(Key::Deafen),
    };
    let talk = cx.try_global::<VoiceKeys>().map(|k| Arc::clone(&k.talk));
    let global = GlobalKeys::start(APP_ID, names, move |event| {
        let what = match event {
            KeyEvent::Mute => Toggle::Mute,
            KeyEvent::Deafen => Toggle::Deafen,
            KeyEvent::PushToTalk(down) => {
                if let Some(talk) = &talk {
                    talk.key(down);
                }
                return;
            }
        };
        // Full: the user pressed far over the toggle budget.
        let _ = tx.try_send(what);
    });
    let (mut status, mut held) = (global.status(), global.held());
    if cx.has_global::<VoiceKeys>() {
        let keys = cx.global_mut::<VoiceKeys>();
        global.watch(keys.watched);
        keys.global = Some(Arc::new(global));
    }
    cx.spawn(async move |cx| {
        let statuses = cx.spawn(async move |cx| {
            let mut asked = false;
            loop {
                let now = status.borrow_and_update().clone();
                if now.backend == Backend::Portal && !now.refused && !asked {
                    asked = true;
                    let holds = holds(&now);
                    cx.update(|cx| (!holds).then(|| bind_again(cx)));
                }
                cx.update(|cx| show_status(now, cx));
                if status.changed().await.is_err() {
                    break;
                }
            }
        });
        let lights = cx.spawn(async move |cx| {
            while held.changed().await.is_ok() {
                let seen = *held.borrow_and_update();
                cx.update(|cx| {
                    if cx.has_global::<VoiceKeys>() {
                        see(seen, cx);
                    }
                });
            }
        });
        while let Some(what) = presses.recv().await {
            cx.update(|cx| toggle(what, cx));
        }
        drop((statuses, lights));
    })
}

/// Takes which keys are down, as the operating system's side sees them.
pub(super) fn see(seen: Held, cx: &mut App) {
    cx.global_mut::<VoiceKeys>().seen = seen;
    show_held(cx);
    show_talk(cx);
}

/// Whether the desktop holds keys of ours.
pub(super) fn holds(status: &KeysStatus) -> bool {
    status.unnamed || status.triggers != Default::default()
}

pub(super) fn show_status(status: KeysStatus, cx: &mut App) {
    let Some(now) = cx.try_global::<VoiceKeys>().map(|k| k.now.clone()) else {
        return;
    };
    now.update(cx, |now, cx| {
        if now.status != status {
            now.status = status;
            cx.notify();
        }
    });
    arm(cx);
}

/// The desktop held the keys in an earlier run and lists none now: some
/// want to be asked in each run, and answer without a dialog.
fn bind_again(cx: &mut App) {
    let Some(keys) = cx.try_global::<VoiceKeys>() else {
        return;
    };
    let voice = keys.settings.group(SettingGroup::Voice);
    if !voice.bool(registry::KEYS_BOUND) {
        return;
    }
    let picked = keys.picked();
    let wanted = Watched {
        push_to_talk: picked.talk_key,
        mute: picked.mute,
        deafen: picked.deafen,
    };
    AppVoiceKeys::bind_now(wanted, cx).detach();
}
