//! What is known of a stream beside its pictures. The engine reads it only
//! while something on the screen shows it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use owncord_proto::SessionId;
use tokio::sync::Notify;

use super::{Key, PictureSize, Shared, VideoSource, VideoStage, VideoView, VideoViews};

/// How a stream goes. What is not known (yet) is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamInfo {
    /// The size this user's own goes out in, which can be smaller than its
    /// pictures. Someone else's is in [`super::VideoView::arrived`].
    pub size: Option<PictureSize>,
    /// The pictures a second of this user's own.
    pub fps: Option<u32>,
    /// Pictures a second that this user's own shared screen gives, before the
    /// encoder.
    pub captured: Option<u32>,
    /// Bits a second.
    pub bps: Option<u64>,
    /// The video format's name, "H.264".
    pub codec: Option<Arc<str>>,
    /// What encodes this user's own, by its own name: "libvpx".
    pub encoder: Option<Arc<str>>,
    /// The sizes this user's own goes out in, the largest first.
    pub copies: Vec<StreamCopy>,
    /// Lost packets of a thousand, lately.
    pub loss_permille: Option<u16>,
    /// What holds this user's own back.
    pub limit: Option<StreamLimit>,
}

/// One of the sizes a stream goes out in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamCopy {
    /// The size.
    pub size: PictureSize,
    /// Its pictures a second; `None` while nobody watches this one.
    pub fps: Option<u32>,
}

/// Why a stream goes out smaller, slower or worse than what was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StreamLimit {
    /// The connection takes no more.
    Upload,
    /// The computer makes no more.
    Computer,
    /// The server lets a person send no more than so many bits a second.
    Server(u64),
    /// Nobody watches, so it rests.
    Unwatched,
}

#[derive(Debug, Default)]
pub(super) struct Infos {
    watches: HashMap<u64, (Key, Arc<Notify>)>,
    known: HashMap<Key, StreamInfo>,
}

impl VideoViews {
    /// Asks how `source` in the call of `session` goes, until the watch is
    /// dropped.
    pub fn watch_info(&self, session: SessionId, source: VideoSource) -> InfoWatch {
        InfoWatch::new(&self.0, Key::Call(session, source))
    }
}

impl VideoView {
    /// Asks how its source goes, as [`VideoViews::watch_info`] does.
    pub fn watch_info(&self) -> InfoWatch {
        let state = self.shared.state();
        let key = state.views.get(&self.id).map_or(Key::Preview, |v| v.key);
        drop(state);
        InfoWatch::new(&self.shared, key)
    }
}

/// One place on the screen that shows a [`StreamInfo`]; dropping it ends the
/// readings.
#[derive(Debug)]
pub struct InfoWatch {
    shared: Arc<Shared>,
    key: Key,
    id: u64,
    wake: Arc<Notify>,
}

impl InfoWatch {
    fn new(shared: &Arc<Shared>, key: Key) -> Self {
        let wake = Arc::new(Notify::new());
        let mut state = shared.state();
        let id = state.id();
        state.infos.watches.insert(id, (key, wake.clone()));
        drop(state);
        shared.wanted.notify_one();
        Self {
            shared: shared.clone(),
            key,
            id,
            wake,
        }
    }

    /// What is known now; nothing before the first reading.
    pub fn now(&self) -> StreamInfo {
        let state = self.shared.state();
        state
            .infos
            .known
            .get(&self.key)
            .cloned()
            .unwrap_or_default()
    }

    /// Waits until that changed. A change since the last wait ends it at
    /// once.
    pub async fn changed(&self) {
        self.wake.notified().await;
    }
}

impl Drop for InfoWatch {
    fn drop(&mut self) {
        let mut state = self.shared.state();
        let infos = &mut state.infos;
        infos.watches.remove(&self.id);
        if !infos.watches.values().any(|(key, _)| *key == self.key) {
            infos.known.remove(&self.key);
        }
        drop(state);
        self.shared.wanted.notify_one();
    }
}

impl VideoStage {
    /// The sources in `session` whose [`StreamInfo`] is on the screen.
    pub fn infos_wanted(&self, session: SessionId) -> HashSet<VideoSource> {
        let state = self.0.state();
        let of = |(key, _): &(Key, _)| match key {
            Key::Call(of, source) if *of == session => Some(*source),
            _ => None,
        };
        state.infos.watches.values().filter_map(of).collect()
    }

    /// Tells how `source` goes.
    pub fn tell_info(&self, session: SessionId, source: VideoSource, info: StreamInfo) {
        let key = Key::Call(session, source);
        let mut state = self.0.state();
        let infos = &mut state.infos;
        let mut watched = false;
        for (_, wake) in infos.watches.values().filter(|(of, _)| *of == key) {
            watched = true;
            wake.notify_one();
        }
        if watched {
            infos.known.insert(key, info);
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_proto::UserId;

    use super::super::{VideoKind, video_channel};
    use super::*;

    fn session(id: u64) -> SessionId {
        SessionId::new(id).unwrap()
    }

    fn screen(user: i64) -> VideoSource {
        VideoSource {
            user: UserId::new(user).unwrap(),
            kind: VideoKind::Screen,
        }
    }

    #[test]
    fn a_stream_is_read_only_while_its_info_shows() {
        let (views, stage) = video_channel();
        let info = StreamInfo {
            bps: Some(5_800_000),
            ..StreamInfo::default()
        };
        // Nobody asked: nothing is kept.
        stage.tell_info(session(1), screen(5), info.clone());
        assert!(stage.infos_wanted(session(1)).is_empty());
        let tile = views.watch_info(session(1), screen(5));
        assert_eq!(tile.now(), StreamInfo::default());
        let window = views.open(session(1), screen(5)).watch_info();
        assert_eq!(stage.infos_wanted(session(1)), [screen(5)].into());
        // The same user id on another server is someone else.
        assert!(stage.infos_wanted(session(2)).is_empty());
        stage.tell_info(session(1), screen(5), info.clone());
        assert_eq!((tile.now(), window.now()), (info.clone(), info.clone()));
        drop(tile);
        assert_eq!(window.now(), info, "the other one still shows it");
        drop(window);
        assert!(stage.infos_wanted(session(1)).is_empty());
        let again = views.watch_info(session(1), screen(5));
        assert_eq!(again.now(), StreamInfo::default(), "nothing old");
    }
}
