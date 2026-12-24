//! A stand-in for the system's notices and for the sound output.

use std::sync::{Arc, Mutex};

use owncord_client::platform::{Notice, NoticeTag, NoticeTarget, Notifier};
use owncord_client::sounds::{AppSound, Playback, SoundOut};

/// Shows and plays nothing, and keeps what it was given.
#[derive(Default)]
pub struct Recorder {
    /// The notices shown.
    pub notices: Mutex<Vec<Notice>>,
    /// The notices taken down.
    pub withdrawn: Mutex<Vec<NoticeTag>>,
    /// The servers whose notices were taken down.
    pub servers: Mutex<Vec<Arc<str>>>,
    /// Whether it can say something about the app itself.
    pub up: bool,
    /// What the app said while it could.
    pub said: Mutex<Vec<String>>,
    /// The notice a click can reach: its token and target.
    pub live: Option<(String, NoticeTarget)>,
    /// The sounds played, and the device they were for.
    pub played: Mutex<Vec<(Playback, String)>>,
    /// Every sound played so far: number `id` has the id `id`, from 1.
    pub all: Mutex<Vec<AppSound>>,
    /// The ids of the sounds cut.
    pub stopped: Mutex<Vec<u64>>,
}

impl Notifier for Recorder {
    fn clicked(&self, token: &str) -> Option<NoticeTarget> {
        let (live, target) = self.live.as_ref()?;
        (token == live).then(|| target.clone())
    }
    fn show(&self, notice: Notice) {
        self.notices.lock().unwrap().push(notice);
    }
    fn withdraw(&self, tag: &NoticeTag) {
        self.withdrawn.lock().unwrap().push(tag.clone());
    }
    fn withdraw_server(&self, server: &Arc<str>) {
        self.servers.lock().unwrap().push(Arc::clone(server));
    }
    fn tell(&self, _: &str, body: &str) -> bool {
        if self.up {
            self.said.lock().unwrap().push(body.to_owned());
        }
        self.up
    }
}

impl SoundOut for Recorder {
    fn play(&self, playback: Playback, device: &str) -> u64 {
        let mut all = self.all.lock().unwrap();
        all.push(playback.sound);
        self.played
            .lock()
            .unwrap()
            .push((playback, device.to_owned()));
        all.len() as u64
    }
    fn stop(&self, id: u64) {
        self.stopped.lock().unwrap().push(id);
    }
}
