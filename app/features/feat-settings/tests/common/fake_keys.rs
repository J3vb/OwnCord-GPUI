//! The app's voice keys, as a test drives them.

use std::cell::{Cell, RefCell};

use feat_settings::{KeysNow, VoiceKeysApi};
use gpui::{App, AppContext as _, Entity, Task};
use owncord_client::platform::global_keys::{Backend, BindError, KeyCode, KeysStatus, Watched};

pub struct FakeKeys {
    pub now: Entity<KeysNow>,
    pub testing: Cell<bool>,
    pub picking: Cell<bool>,
    /// The places that show the microphone's level.
    pub levels: Cell<i32>,
    /// The key the user presses next for push-to-talk; without one the
    /// capture goes on.
    pub press: Cell<Option<KeyCode>>,
    /// What the desktop answers to the next bind.
    pub answer: RefCell<Option<Result<KeysStatus, BindError>>>,
    pub binds: RefCell<Vec<Watched>>,
    pub configured: Cell<u32>,
}

impl FakeKeys {
    pub fn new(cx: &mut App) -> Self {
        let now = cx.new(|_| KeysNow {
            status: KeysStatus {
                backend: Backend::Polling,
                ..KeysStatus::default()
            },
            ..KeysNow::default()
        });
        Self {
            now,
            testing: Cell::default(),
            picking: Cell::default(),
            levels: Cell::default(),
            press: Cell::default(),
            answer: RefCell::default(),
            binds: RefCell::default(),
            configured: Cell::default(),
        }
    }
}

impl VoiceKeysApi for FakeKeys {
    fn now(&self) -> Entity<KeysNow> {
        self.now.clone()
    }
    fn test(&self, on: bool, _: &mut App) {
        self.testing.set(on);
    }
    fn show_level(&self, on: bool, _: &mut App) {
        self.levels.set(self.levels.get() + if on { 1 } else { -1 });
    }
    fn picking(&self, on: bool, _: &mut App) {
        self.picking.set(on);
    }
    fn capture(&self, cx: &mut App) -> Option<Task<Option<KeyCode>>> {
        let press = self.press.take();
        Some(cx.background_executor().spawn(async move {
            match press {
                Some(key) => Some(key),
                None => std::future::pending().await,
            }
        }))
    }
    fn bind(&self, keys: Watched, cx: &mut App) -> Task<Result<KeysStatus, BindError>> {
        self.binds.borrow_mut().push(keys);
        match self.answer.borrow_mut().take() {
            Some(answer) => Task::ready(answer),
            None => cx.background_executor().spawn(std::future::pending()),
        }
    }
    fn configure(&self, _: &mut App) -> Task<Result<(), BindError>> {
        self.configured.set(self.configured.get() + 1);
        Task::ready(Ok(()))
    }
}
