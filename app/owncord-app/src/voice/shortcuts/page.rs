//! What the keys page of the settings asks of the shortcuts.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/pages/main-page/globalVoiceKeys.ts` and
//! `Client/src/features/settings/GlobalKeybinds.ts`.

use std::rc::Rc;
use std::sync::Arc;

use feat_settings::{KeysNow, VoiceKeysApi};
use gpui::{App, Entity, Task};
use owncord_bridge::ask;
use owncord_client::platform::global_keys::{BindError, KeyCode, KeysStatus, Watched};
use owncord_client::settings::registry;
use owncord_client::{SettingValue, SettingsStore};

use super::system::holds;
use super::{VoiceKeys, follow};

/// Saves the push-to-talk key of `asked` once the desktop holds it.
pub(super) fn keep_talk_key(settings: &SettingsStore, asked: Watched, now: &KeysStatus) {
    if let Some(key) = asked.push_to_talk.filter(|_| now.push_to_talk_works()) {
        let code = SettingValue::Int(i64::from(key.vk()));
        settings.set(registry::PUSH_TO_TALK_KEY, code).ok();
    }
}

/// [`VoiceKeysApi`] over the app's keys.
pub(crate) struct AppVoiceKeys(Entity<KeysNow>);

impl AppVoiceKeys {
    /// The keys, once [`start`](super::start) ran.
    pub(crate) fn of(cx: &App) -> Option<Rc<dyn VoiceKeysApi>> {
        let now = cx.try_global::<VoiceKeys>()?.now.clone();
        Some(Rc::new(Self(now)))
    }

    /// Binds and remembers whether the desktop holds the keys. A bind the
    /// user cancelled is not asked for again in the next run.
    pub(super) fn bind_now(wanted: Watched, cx: &mut App) -> Task<Result<KeysStatus, BindError>> {
        let Some((global, settings)) = cx
            .try_global::<VoiceKeys>()
            .and_then(|k| Some((k.global.clone()?, Arc::clone(&k.settings))))
        else {
            return Task::ready(Err(BindError::Unsupported));
        };
        let status = global.status();
        let bound = ask(
            cx,
            BindError::Failed,
            async move { global.bind(wanted).await },
        );
        cx.spawn(async move |_| {
            let bound = bound.await;
            let now = status.borrow().clone();
            let remember = match bound {
                Ok(()) => Some(holds(&now)),
                Err(BindError::Cancelled) if !holds(&now) => Some(false),
                Err(_) => None,
            };
            if let Some(on) = remember {
                settings
                    .set(registry::KEYS_BOUND, SettingValue::Bool(on))
                    .ok();
            }
            bound.map(|()| now)
        })
    }
}

impl VoiceKeysApi for AppVoiceKeys {
    fn now(&self) -> Entity<KeysNow> {
        self.0.clone()
    }

    fn test(&self, on: bool, cx: &mut App) {
        if cx.has_global::<VoiceKeys>() {
            cx.global_mut::<VoiceKeys>().testing = on;
            follow(cx);
        }
    }

    fn show_level(&self, on: bool, cx: &mut App) {
        if cx.has_global::<VoiceKeys>() {
            let keys = cx.global_mut::<VoiceKeys>();
            keys.levels = if on {
                keys.levels + 1
            } else {
                keys.levels.saturating_sub(1)
            };
            follow(cx);
        }
    }

    fn picking(&self, on: bool, cx: &mut App) {
        if cx.has_global::<VoiceKeys>() {
            cx.global_mut::<VoiceKeys>().picking = on;
        }
    }

    fn capture(&self, cx: &mut App) -> Option<Task<Option<KeyCode>>> {
        let global = cx.try_global::<VoiceKeys>()?.global.clone()?;
        let key = global.capture()?;
        Some(
            cx.background_executor()
                .spawn(async move { key.await.ok() }),
        )
    }

    fn bind(&self, keys: Watched, cx: &mut App) -> Task<Result<KeysStatus, BindError>> {
        // The desktop's dialog outlives the page, and so does its outcome.
        let settings = (cx.try_global::<VoiceKeys>()).map(|k| Arc::clone(&k.settings));
        let bound = Self::bind_now(keys, cx);
        let (tx, rx) = tokio::sync::oneshot::channel();
        cx.background_executor()
            .spawn(async move {
                let bound = bound.await;
                if let (Some(settings), Ok(now)) = (settings, &bound) {
                    keep_talk_key(&settings, keys, now);
                }
                let _ = tx.send(bound);
            })
            .detach();
        cx.background_executor()
            .spawn(async move { rx.await.unwrap_or(Err(BindError::Failed)) })
    }

    fn configure(&self, cx: &mut App) -> Task<Result<(), BindError>> {
        let Some(global) = cx.try_global::<VoiceKeys>().and_then(|k| k.global.clone()) else {
            return Task::ready(Err(BindError::Unsupported));
        };
        ask(
            cx,
            BindError::Failed,
            async move { global.configure().await },
        )
    }
}
