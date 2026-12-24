//! The call view's tiles (UI-68, UI-70): who is in the call, whose camera
//! and shared screen it shows, and where each goes.
//!
//! The rules follow the current client (J3vb/OwnCord
//! `Client/src/features/voice/videoGrid/`, AGPL-3.0): a shared screen plays
//! only after "Watch stream"; a pinned tile is Large and first; the stage is
//! a tile in focus with the others small below it, and what the user had
//! arranged comes back when it ends; people without video sit in a strip
//! while a video shows, and as cards when none does. Pure: no GPUI.

mod ended;

use std::collections::{HashMap, HashSet};

use std::sync::Arc;

use owncord_client::types::{ChannelId, SessionId, UserId, VideoKind, VideoSource, VoiceWatching};

use super::stage::{ASPECT_SLACK, WIDE};
use ended::Ended;
pub use ended::StreamEnded;

use crate::call::tile_pack::TileSize;

/// Somebody in the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallPerson {
    /// Their id.
    pub user: UserId,
    /// Their name; empty while it is not known.
    pub name: Arc<str>,
    /// Their picture, as the server names it.
    pub avatar: Option<Arc<str>>,
    /// It is this user.
    pub me: bool,
    /// They speak now.
    pub speaking: bool,
    /// Their microphone is off.
    pub muted: bool,
    /// They hear nobody.
    pub deafened: bool,
    /// Their camera is on.
    pub camera: bool,
    /// They share a screen.
    pub live: bool,
    /// They share music.
    pub music: bool,
}

/// What the user chose in the View menu, kept over calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallViewChoices {
    /// People without video are shown next to a video.
    pub people: bool,
    /// The user's own camera is shown.
    pub self_camera: bool,
    /// The strip with those people is open.
    pub strip: bool,
    /// The chat is beside the call.
    pub chat: bool,
    /// The width of that chat, in pixels.
    pub chat_width: u32,
    /// Cameras play by themselves; else each waits for a click.
    pub auto_play: bool,
    /// The user sees their own camera as in a mirror.
    pub mirror: bool,
}

impl Default for CallViewChoices {
    fn default() -> Self {
        Self {
            people: true,
            self_camera: true,
            strip: true,
            chat: true,
            chat_width: 320,
            auto_play: true,
            mirror: false,
        }
    }
}

/// The tile in focus, on the stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Focus {
    pub(super) on: VideoSource,
    /// Tiles the user arranged since: drawn as arranged.
    pub(super) touched: HashSet<VideoSource>,
}

/// The tiles of the call.
#[derive(Debug, Clone, Default)]
pub struct CallGrid {
    place: Option<(SessionId, ChannelId)>,
    people: Vec<CallPerson>,
    /// The videos in the order they came.
    videos: Vec<VideoSource>,
    sizes: HashMap<VideoSource, TileSize>,
    /// The last one pinned first.
    pub(super) pinned: Vec<VideoSource>,
    pub(super) focus: Option<Focus>,
    /// Shared screens the user watches.
    watched: HashSet<UserId>,
    /// Those of them that ended just now. They keep their place for a while,
    /// so one that is shared again goes on.
    ended: Vec<Ended>,
    /// Counts these endings.
    endings: u64,
    /// Whose music the user listens to.
    listening: Option<UserId>,
    /// Whose screens and music the others watch and hear.
    others: Arc<[VoiceWatching]>,
    /// Cameras the user stopped.
    stopped: HashSet<UserId>,
    /// Cameras the user started, while they do not play by themselves.
    started: HashSet<UserId>,
    /// Videos that play in a window of their own.
    popped: HashSet<VideoSource>,
    /// The whole call is in a window of its own.
    out: bool,
    /// Counts the asks to bring that window to the front.
    raised: u64,
    /// The shape of each picture.
    shapes: HashMap<VideoSource, f32>,
    pub(super) choices: CallViewChoices,
}

fn default_size(kind: VideoKind) -> TileSize {
    match kind {
        VideoKind::Screen => TileSize::Large,
        _ => TileSize::Medium,
    }
}

fn screen_of(user: UserId) -> VideoSource {
    VideoSource {
        user,
        kind: VideoKind::Screen,
    }
}

impl CallGrid {
    /// No call.
    pub fn new() -> Self {
        Self::default()
    }

    /// The call this is about.
    pub fn place(&self) -> Option<(SessionId, ChannelId)> {
        self.place
    }

    /// Everybody in the call, in the order they came.
    pub fn people(&self) -> &[CallPerson] {
        &self.people
    }

    /// Who `user` is, when they are in the call.
    pub fn person(&self, user: UserId) -> Option<&CallPerson> {
        self.people.iter().find(|p| p.user == user)
    }

    /// The View menu's choices.
    pub fn choices(&self) -> CallViewChoices {
        self.choices
    }

    /// Sets the View menu's choices. Whether they changed.
    pub fn set_choices(&mut self, choices: CallViewChoices) -> bool {
        std::mem::replace(&mut self.choices, choices) != choices
    }

    /// Takes who is in the call at `place` now. Another call starts anew.
    /// Whether anything changed.
    pub fn set_people(
        &mut self,
        place: Option<(SessionId, ChannelId)>,
        mut people: Vec<CallPerson>,
    ) -> bool {
        if place != self.place {
            *self = Self {
                // Its window goes along to another channel.
                out: self.out && place.is_some(),
                raised: self.raised,
                endings: self.endings,
                place,
                choices: self.choices,
                ..Self::default()
            };
        } else {
            // A name that is not known now (another server is open) stays.
            for p in people.iter_mut().filter(|p| p.name.is_empty()) {
                if let Some(was) = self.person(p.user) {
                    p.name = Arc::clone(&was.name);
                }
            }
            if people == self.people {
                return false;
            }
        }
        let before = std::mem::replace(&mut self.people, people);
        let videos: Vec<VideoSource> = self
            .people
            .iter()
            .flat_map(|p| {
                let source = |kind| VideoSource { user: p.user, kind };
                let screen = p.live.then(|| source(VideoKind::Screen));
                let camera = p.camera.then(|| source(VideoKind::Camera));
                screen.into_iter().chain(camera)
            })
            .collect();
        let shares = |user: UserId| videos.contains(&screen_of(user));
        self.note_endings(before, shares);
        let ended = &self.ended;
        self.videos
            .retain(|v| videos.contains(v) || ended.iter().any(|e| screen_of(e.who.user) == *v));
        for v in videos {
            if !self.videos.contains(&v) {
                self.videos.push(v);
            }
        }
        self.forget_gone();
        let in_call = |u: &UserId| self.people.iter().any(|p| p.user == *u);
        self.stopped.retain(in_call);
        self.started.retain(in_call);
        self.listening.take_if(|u| !in_call(u));
        true
    }

    /// Takes whose screens and music the others watch and hear. Whether that
    /// changed.
    pub fn set_others(&mut self, others: Arc<[VoiceWatching]>) -> bool {
        let changed = self.others != others;
        self.others = others;
        changed
    }

    /// The others in the call of whom `does` says so, after the user when
    /// `me`.
    fn who(&self, me: bool, does: impl Fn(&VoiceWatching) -> bool) -> Vec<&CallPerson> {
        let one = |p: &&CallPerson| {
            if p.me {
                return me;
            }
            self.others.iter().any(|w| w.user_id == p.user && does(w))
        };
        let mut who: Vec<_> = self.people.iter().filter(one).collect();
        who.sort_by_key(|p| !p.me);
        who
    }

    /// Who watches the screen `user` shares, the user first.
    pub fn viewers(&self, user: UserId) -> Vec<&CallPerson> {
        self.who(self.watched.contains(&user), |w| w.user_ids.contains(&user))
    }

    /// Who listens to the music `user` shares, the user first.
    pub fn listeners(&self, user: UserId) -> Vec<&CallPerson> {
        self.who(self.listening == Some(user), |w| w.music_id == Some(user))
    }

    /// Whose music the user listens to. They may have stopped sharing a
    /// moment ago.
    pub fn listening(&self) -> Option<UserId> {
        self.listening
    }

    /// Whose music the user hears now.
    pub fn hears(&self) -> Option<&CallPerson> {
        self.person(self.listening?).filter(|p| p.music)
    }

    /// [`Self::listening`], when the call is on `session`.
    pub(crate) fn hears_in(&self, session: SessionId) -> Option<UserId> {
        self.listening
            .filter(|_| self.place.is_some_and(|p| p.0 == session))
    }

    /// Listens to the music of `user`, or to nobody's. Whether that changed
    /// anything.
    pub fn listen(&mut self, user: Option<UserId>) -> bool {
        if user.is_some_and(|u| !self.person(u).is_some_and(|p| p.music && !p.me)) {
            return false;
        }
        std::mem::replace(&mut self.listening, user) != user
    }

    /// Whether there is something to see or to listen to, beyond the people.
    pub fn anything_shared(&self) -> bool {
        self.videos().next().is_some() || self.music().next().is_some()
    }

    /// Whose music has a tile, in order.
    pub(super) fn music(&self) -> impl Iterator<Item = UserId> {
        let shares = |p: &&CallPerson| p.music && !p.me;
        self.people.iter().filter(shares).map(|p| p.user)
    }

    /// The videos with a tile, in order: the user's own camera only when it
    /// is to be shown.
    pub fn videos(&self) -> impl Iterator<Item = VideoSource> {
        let hidden = |v: &VideoSource| {
            v.kind == VideoKind::Camera
                && !self.choices.self_camera
                && self.person(v.user).is_some_and(|p| p.me)
        };
        self.videos.iter().copied().filter(move |v| !hidden(v))
    }

    /// Whether the user's own camera or screen.
    pub fn own(&self, source: VideoSource) -> bool {
        self.person(source.user).is_some_and(|p| p.me)
    }

    /// Whether `source` plays, or waits for a click.
    pub fn plays(&self, source: VideoSource) -> bool {
        let user = source.user;
        if self.own(source) {
            return true;
        }
        match source.kind {
            VideoKind::Screen => self.watched.contains(&user),
            _ if self.choices.auto_play => !self.stopped.contains(&user),
            _ => self.started.contains(&user),
        }
    }

    /// Plays `source`, or stops it. Whether that changed anything.
    pub fn play(&mut self, source: VideoSource, on: bool) -> bool {
        if self.own(source) || !self.videos.contains(&source) || self.plays(source) == on {
            return false;
        }
        let user = source.user;
        match (source.kind, on) {
            (VideoKind::Screen, true) => {
                self.watched.insert(user);
            }
            (VideoKind::Screen, false) => {
                self.watched.remove(&user);
            }
            (_, true) => {
                self.stopped.remove(&user);
                self.started.insert(user);
            }
            (_, false) => {
                self.started.remove(&user);
                self.stopped.insert(user);
            }
        }
        // What nobody watches leaves the stage, and its window closes.
        if !on {
            self.focus.take_if(|f| f.on == source);
            self.popped.remove(&source);
            self.let_go_of(source);
        }
        true
    }

    /// Whether `source` plays in a window of its own.
    pub fn popped(&self, source: VideoSource) -> bool {
        self.popped.contains(&source)
    }

    /// The videos in windows of their own.
    pub fn pop_outs(&self) -> impl Iterator<Item = VideoSource> {
        self.popped.iter().copied()
    }

    /// Moves `source` to a window of its own, or back into the call. One
    /// that waited for a click plays there. Whether that changed anything.
    pub fn pop_out(&mut self, source: VideoSource, out: bool) -> bool {
        if !self.videos.contains(&source) || self.popped(source) == out {
            return false;
        }
        if out {
            self.play(source, true);
            self.focus.take_if(|f| f.on == source);
            self.popped.insert(source)
        } else {
            self.popped.remove(&source)
        }
    }

    /// Whether the whole call is in a window of its own.
    pub fn out(&self) -> bool {
        self.out
    }

    /// How often that window was asked to the front.
    pub fn raised(&self) -> u64 {
        self.raised
    }

    /// Asks the call's own window to the front.
    pub fn raise(&mut self) {
        self.raised += 1;
    }

    /// Moves the whole call to a window of its own, or back. Whether that
    /// changed anything.
    pub(crate) fn set_out(&mut self, out: bool) -> bool {
        let out = out && self.place.is_some();
        std::mem::replace(&mut self.out, out) != out
    }

    /// The users whose shared screen is watched, by id: the server's list.
    pub fn watched(&self) -> Vec<UserId> {
        let mut users: Vec<UserId> = self.watched.iter().copied().collect();
        users.sort_unstable();
        users
    }

    /// The size of the tile of `source` as the user sees it.
    pub fn size(&self, source: VideoSource) -> TileSize {
        match &self.focus {
            // It plays elsewhere: only the way back is here.
            _ if self.popped(source) => TileSize::Small,
            Some(f) if f.on == source => TileSize::Large,
            Some(f) if !f.touched.contains(&source) => TileSize::Small,
            _ if self.pinned.contains(&source) => TileSize::Large,
            _ => self.chosen_size(source),
        }
    }

    fn chosen_size(&self, source: VideoSource) -> TileSize {
        let size = self.sizes.get(&source).copied();
        size.unwrap_or_else(|| default_size(source.kind))
    }

    /// Gives the tile of `source` a size of its own. On the stage that ends
    /// the stage; a pinned tile is no longer pinned.
    pub fn set_size(&mut self, source: VideoSource, size: TileSize) {
        self.arranged(source);
        self.pinned.retain(|p| *p != source);
        self.sizes.insert(source, size);
    }

    /// Whether the tile of `source` is pinned.
    pub fn pinned(&self, source: VideoSource) -> bool {
        match &self.focus {
            Some(f) if f.on == source => true,
            Some(f) if !f.touched.contains(&source) => false,
            _ => self.pinned.contains(&source),
        }
    }

    /// Pins the tile of `source`, or no longer. On the stage that ends the
    /// stage.
    pub fn toggle_pin(&mut self, source: VideoSource) {
        let was = self.pinned(source);
        self.arranged(source);
        self.pinned.retain(|p| *p != source);
        if !was {
            self.pinned.insert(0, source);
        }
    }

    /// The user arranged the tile of `source` by hand.
    fn arranged(&mut self, source: VideoSource) {
        self.focus.take_if(|f| f.on == source);
        if let Some(f) = &mut self.focus {
            f.touched.insert(source);
        }
    }

    /// The pictures of `source` have this shape. Whether the tiles have to
    /// be placed anew.
    pub fn set_shape(&mut self, source: VideoSource, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 || !self.videos.contains(&source) {
            return false;
        }
        #[expect(clippy::cast_precision_loss, reason = "picture sizes are small")]
        let shape = width as f32 / height as f32;
        let was = self.shape(source);
        if (shape - was).abs() <= was * ASPECT_SLACK {
            return false;
        }
        self.shapes.insert(source, shape);
        true
    }

    /// Width over height of the pictures of `source`.
    pub fn shape(&self, source: VideoSource) -> f32 {
        self.shapes.get(&source).copied().unwrap_or(WIDE)
    }

    /// Who shares a screen: the user, and the others in order.
    pub fn sharing(&self) -> (bool, Vec<&CallPerson>) {
        let live = || self.people.iter().filter(|p| p.live);
        (live().any(|p| p.me), live().filter(|p| !p.me).collect())
    }

    /// The people without a video tile, in order.
    pub fn without_video(&self) -> impl Iterator<Item = &CallPerson> {
        self.people
            .iter()
            .filter(|p| !self.videos().any(|v| v.user == p.user))
    }
}

#[cfg(test)]
mod tests;
