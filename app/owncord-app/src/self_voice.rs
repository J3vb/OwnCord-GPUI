//! The user's own mute and deafen, kept across restarts (J3vb/OwnCord
//! `Client/src/stores/voiceSelfPrefs.ts`). A moderator's is not kept.

use std::sync::Arc;

use gpui::{App, Entity, Subscription};
use owncord_client::settings::{SettingGroup, registry};
use owncord_client::{SettingValue, SettingsStore};
use owncord_viewmodel::{SelfVoice, ViewModels, VoiceCall, VoiceControl};

/// Puts the saved controls in place, hands them to `send` and saves every
/// later change. A mute or deafen written to the settings by someone else,
/// the import of the current client's, joins them at once: it can close the
/// microphone, never open it. Keep what it returns for the app's life.
pub fn keep(
    store: Arc<SettingsStore>,
    models: &Entity<ViewModels>,
    send: impl Fn(VoiceControl) + 'static,
    cx: &mut App,
) -> Subscription {
    let start = saved(&store);
    let voice = models.read(cx).voice.clone();
    voice.update(cx, |v, _| *v.controls_mut() = start);
    send(VoiceControl::Mute(start.muted()));
    send(VoiceControl::Deafen(start.deafened()));
    let mut changes = store.subscribe(SettingGroup::Voice);
    let (weak, written) = (voice.downgrade(), Arc::clone(&store));
    cx.spawn(async move |cx| {
        while changes.changed().await.is_ok() {
            let other = saved(&written);
            let joined = weak.update(cx, |v, cx| {
                let now = v.controls();
                let next = now.joined(other);
                if next != now {
                    *v.controls_mut() = next;
                    send(VoiceControl::Mute(next.muted()));
                    send(VoiceControl::Deafen(next.deafened()));
                    cx.notify();
                }
            });
            if joined.is_err() {
                return;
            }
        }
    })
    .detach();
    cx.observe(&voice, move |voice, cx| save(&store, voice.read(cx)))
}

fn saved(store: &SettingsStore) -> SelfVoice {
    let on = |key| store.saved().get(key).and_then(|v| v.as_bool()) == Some(true);
    SelfVoice::saved(
        on(registry::SELF_MUTED),
        on(registry::SELF_DEAFENED),
        on(registry::MUTED_BEFORE_DEAFEN),
    )
}

fn save(store: &SettingsStore, voice: &VoiceCall) {
    let controls = voice.controls();
    // Also under a moderator's mute or deafen, which these do not hold.
    for (key, on) in [
        (registry::SELF_MUTED, controls.muted()),
        (registry::SELF_DEAFENED, controls.deafened()),
        (
            registry::MUTED_BEFORE_DEAFEN,
            controls.muted_before_deafen(),
        ),
    ] {
        // Unchanged values are not written again.
        if store
            .saved()
            .get(key)
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            != on
        {
            store.set(key, SettingValue::Bool(on)).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Instant;

    use gpui::{AppContext as _, TestAppContext};
    use owncord_viewmodel::{Moderation, TimeZone};

    use super::*;

    fn kept(store: &SettingsStore, key: &str) -> bool {
        store.saved().get(key).and_then(|v| v.as_bool()) == Some(true)
    }

    fn start(
        cx: &mut TestAppContext,
        store: &Arc<SettingsStore>,
    ) -> (Entity<ViewModels>, Rc<RefCell<Vec<VoiceControl>>>) {
        let sent = Rc::new(RefCell::new(Vec::new()));
        let out = Rc::clone(&sent);
        let models = cx.update(|cx| {
            let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            let store = Arc::clone(store);
            keep(store, &models, move |c| out.borrow_mut().push(c), cx).detach();
            models
        });
        (models, sent)
    }

    #[gpui::test]
    fn a_deafen_is_there_again_after_a_restart(cx: &mut TestAppContext) {
        let store = Arc::new(SettingsStore::new());
        let (models, _) = start(cx, &store);
        cx.update(|cx| {
            models.update(cx, |m, cx| m.toggle_deafen(Instant::now(), cx));
        });
        cx.run_until_parked();
        assert!(kept(&store, registry::SELF_DEAFENED));
        assert!(kept(&store, registry::SELF_MUTED));

        let (models, sent) = start(cx, &store);
        cx.update(|cx| {
            let controls = models.read(cx).voice.read(cx).controls();
            assert!(controls.muted() && controls.deafened());
        });
        assert_eq!(
            *sent.borrow(),
            [VoiceControl::Mute(true), VoiceControl::Deafen(true)]
        );
        // Undeafening opens the microphone: it was open before.
        cx.update(|cx| {
            models.update(cx, |m, cx| m.toggle_deafen(Instant::now(), cx));
        });
        cx.run_until_parked();
        assert!(!kept(&store, registry::SELF_DEAFENED));
        assert!(!kept(&store, registry::SELF_MUTED));
    }

    #[gpui::test]
    fn a_mute_from_before_the_deafen_stays(cx: &mut TestAppContext) {
        let store = Arc::new(SettingsStore::new());
        let (models, _) = start(cx, &store);
        cx.update(|cx| {
            models.update(cx, |m, cx| {
                m.toggle_mute(Instant::now(), cx);
                m.toggle_deafen(Instant::now(), cx);
            });
        });
        cx.run_until_parked();

        let (models, _) = start(cx, &store);
        cx.update(|cx| {
            models.update(cx, |m, cx| m.toggle_deafen(Instant::now(), cx));
            let controls = models.read(cx).voice.read(cx).controls();
            assert!(controls.muted() && !controls.deafened());
        });
    }

    /// The mute came with the deafen and goes with it, also while a moderator
    /// mutes the user: their microphone is open once that is lifted.
    #[gpui::test]
    fn an_undeafen_under_a_moderators_mute_leaves_no_mute_behind(cx: &mut TestAppContext) {
        let store = Arc::new(SettingsStore::new());
        let (models, _) = start(cx, &store);
        let press = |cx: &mut TestAppContext| {
            cx.update(|cx| models.update(cx, |m, cx| m.toggle_deafen(Instant::now(), cx)));
            cx.run_until_parked();
            cx.update(|cx| models.read(cx).voice.read(cx).controls())
        };
        assert!(press(cx).muted());
        cx.update(|cx| {
            models.read(cx).voice.clone().update(cx, |v, cx| {
                v.set_moderation(Moderation {
                    muted: true,
                    deafened: false,
                });
                cx.notify();
            });
        });
        assert!(!press(cx).muted());
        assert!(!kept(&store, registry::SELF_MUTED));
    }

    fn import(store: &SettingsStore, muted: bool, deafened: bool) {
        let on = SettingValue::Bool;
        store
            .set_many(&[
                (registry::SELF_MUTED, on(muted)),
                (registry::SELF_DEAFENED, on(deafened)),
                (registry::MUTED_BEFORE_DEAFEN, on(muted && deafened)),
            ])
            .unwrap();
    }

    /// An import writes the current client's controls while the app runs.
    #[gpui::test]
    fn an_imported_mute_and_deafen_hold_at_once(cx: &mut TestAppContext) {
        let store = Arc::new(SettingsStore::new());
        let (models, sent) = start(cx, &store);
        import(&store, true, true);
        cx.run_until_parked();
        assert_eq!(
            sent.borrow()[2..],
            [VoiceControl::Mute(true), VoiceControl::Deafen(true)]
        );
        // The next voice change keeps them: undeafening leaves the mute.
        cx.update(|cx| {
            models.update(cx, |m, cx| m.toggle_deafen(Instant::now(), cx));
            let controls = models.read(cx).voice.read(cx).controls();
            assert!(controls.muted() && !controls.deafened());
        });
        cx.run_until_parked();
        assert!(kept(&store, registry::SELF_MUTED));
    }

    #[gpui::test]
    fn an_import_never_opens_the_microphone(cx: &mut TestAppContext) {
        let store = Arc::new(SettingsStore::new());
        let (models, sent) = start(cx, &store);
        cx.update(|cx| {
            models.update(cx, |m, cx| m.toggle_mute(Instant::now(), cx));
        });
        cx.run_until_parked();
        let before = sent.borrow().len();
        import(&store, false, false);
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(models.read(cx).voice.read(cx).controls().muted());
        });
        assert_eq!(sent.borrow().len(), before);
    }
}
