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

pub use ended::StreamEnded;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use owncord_client::types::{ChannelId, SessionId, UserId, VideoKind, VideoSource, VoiceWatching};

use self::ended::Ended;
use crate::tile_pack::{PAD, PackRect, PackTile, TileSize, pack_tiles};

/// The space between the stage and the row below it, and between the tiles
/// of that row.
pub const STAGE_GAP: f32 = 8.0;
/// The least height of the row below the stage.
const ROW_MIN: f32 = 96.0;
/// The most.
const ROW_MAX: f32 = 128.0;
/// The narrowest tile of that row.
const ROW_TILE_MIN: f32 = 96.0;
/// The row's share of the height.
const ROW_SHARE: f32 = 0.2;
/// The shape of a tile whose picture is not known yet, and of the row's.
const WIDE: f32 = 16.0 / 9.0;

/// A space wider than this (width over height) has the people on its right.
const SIDE_STRIP_RATIO: f32 = 2.4;
/// The height of the people strip below the tiles.
pub const BOTTOM_STRIP: f32 = 96.0;
/// Its width beside them.
pub const SIDE_STRIP: f32 = 200.0;
/// The least the video tiles keep; under it there is no strip.
const MIN_MAIN: f32 = 180.0;

/// The tiles are placed anew only when a picture's shape changes by more
/// than this share.
const ASPECT_SLACK: f32 = 0.02;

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
    /// The user blocked them: their camera waits for a click.
    pub blocked: bool,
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
    /// Cameras play by themselves, but not those of people the user blocked;
    /// else each waits for a click.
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

/// A tile of the call view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TileKey {
    /// Somebody's camera or screen.
    Video(VideoSource),
    /// The music somebody shares.
    Music(UserId),
    /// Somebody without either.
    Person(UserId),
}

/// The tile in focus, on the stage.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Focus {
    on: VideoSource,
    /// Tiles the user arranged since: drawn as arranged.
    touched: HashSet<VideoSource>,
}

/// Where the people without video go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PeoplePlace {
    /// Nowhere: there are none, or they are hidden.
    Hidden,
    /// Cards that fill the view: nobody shows video.
    Cards,
    /// A strip in this part of the view.
    Strip {
        /// Its place.
        area: PackRect,
        /// On the right, from top to bottom; else below, left to right.
        side: bool,
    },
}

/// The call view laid out in a space.
#[derive(Debug, Clone, PartialEq)]
pub struct CallLayout {
    /// Every tile with its place, in the order to draw.
    pub tiles: Vec<(TileKey, PackRect)>,
    /// The people without video that are not among the tiles.
    pub people: PeoplePlace,
    /// A strip is possible here, open or not: the People button works.
    pub strip_works: bool,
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
    pinned: Vec<VideoSource>,
    focus: Option<Focus>,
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
    choices: CallViewChoices,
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
    fn music(&self) -> impl Iterator<Item = UserId> {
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
        let blocked = || self.person(user).is_some_and(|p| p.blocked);
        match source.kind {
            VideoKind::Screen => self.watched.contains(&user),
            _ if self.choices.auto_play && !blocked() => !self.stopped.contains(&user),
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

    /// The tile on the stage.
    pub fn stage(&self) -> Option<VideoSource> {
        self.focus.as_ref().map(|f| f.on)
    }

    /// Puts `source` on the stage, or nothing: the grid.
    pub fn set_stage(&mut self, source: Option<VideoSource>) {
        let source = source.filter(|s| self.videos().any(|v| v == *s) && !self.popped(*s));
        if self.stage() != source {
            self.focus = source.map(|on| Focus {
                on,
                touched: HashSet::new(),
            });
        }
    }

    /// What the Stage button puts on the stage: a watched screen, else a
    /// camera that plays, else the user's own.
    pub fn stage_candidate(&self) -> Option<VideoSource> {
        let playing = || self.videos().filter(|v| self.plays(*v) && !self.popped(*v));
        let of = |kind| playing().find(|v| v.kind == kind && !self.own(*v));
        of(VideoKind::Screen)
            .or_else(|| of(VideoKind::Camera))
            .or_else(|| playing().next())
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

    /// The tiles in a space of this size.
    pub fn layout(&self, width: f32, height: f32) -> CallLayout {
        let mut videos: Vec<VideoSource> = self.videos().collect();
        let without = self.without_video().count();
        if videos.is_empty() && self.music().next().is_none() {
            return CallLayout {
                tiles: Vec::new(),
                people: match without {
                    0 => PeoplePlace::Hidden,
                    _ => PeoplePlace::Cards,
                },
                strip_works: false,
            };
        }
        // The last pinned one first; the packer puts pinned ones on top.
        let place = |v: &VideoSource| self.pinned.iter().position(|p| p == v);
        videos.sort_by_key(|v| place(v).unwrap_or(usize::MAX));

        let shown = without > 0 && self.choices.people;
        let side = width / height > SIDE_STRIP_RATIO;
        let open = shown && self.choices.strip;
        let (beside, below) = match (open, side) {
            (false, _) => (0.0, 0.0),
            (true, true) => (SIDE_STRIP, 0.0),
            (true, false) => (0.0, BOTTOM_STRIP),
        };
        let (w, h) = (width - beside, height - below);
        let strip_works = shown && w >= MIN_MAIN && h >= MIN_MAIN;
        let mut keys: Vec<TileKey> = videos.iter().map(|v| TileKey::Video(*v)).collect();
        let mut tiles: Vec<PackTile> = videos
            .iter()
            .map(|v| PackTile {
                aspect: self.shape(*v),
                size: self.size(*v),
                pinned: self.pinned(*v),
            })
            .collect();
        let plain = |size| PackTile {
            aspect: WIDE,
            size,
            pinned: false,
        };
        for user in self.music() {
            keys.push(TileKey::Music(user));
            tiles.push(plain(TileSize::Medium));
        }
        let person = |p: &CallPerson| (TileKey::Person(p.user), plain(TileSize::Small));
        let staged = |keys: &[TileKey]| {
            let on = self.stage()?;
            // An arranged tile beside the stage: the packer shows that.
            self.focus.as_ref().filter(|f| f.touched.is_empty())?;
            keys.iter().position(|k| *k == TileKey::Video(on))
        };
        // Below the stage they stand in the same row, while that has room.
        if open {
            let (more, small): (Vec<_>, Vec<_>) = self.without_video().map(person).unzip();
            let keys: Vec<TileKey> = keys.iter().copied().chain(more).collect();
            let tiles: Vec<PackTile> = tiles.iter().copied().chain(small).collect();
            let rects = staged(&keys).and_then(|on| stage_layout(width, height, &tiles, on));
            if let Some(rects) = rects {
                return CallLayout {
                    tiles: keys.into_iter().zip(rects).collect(),
                    people: PeoplePlace::Hidden,
                    strip_works: true,
                };
            }
        }
        let (people, w, h) = if strip_works && open {
            let area = PackRect {
                x: if side { w } else { 0.0 },
                y: if side { 0.0 } else { h },
                width: if side { beside } else { width },
                height: if side { height } else { below },
            };
            (PeoplePlace::Strip { area, side }, w, h)
        } else {
            if shown && !strip_works {
                // No room for a strip: tiles among the others.
                for (key, tile) in self.without_video().map(person) {
                    keys.push(key);
                    tiles.push(tile);
                }
            }
            (PeoplePlace::Hidden, width, height)
        };
        let rects = staged(&keys)
            .and_then(|stage| stage_layout(w, h, &tiles, stage))
            .unwrap_or_else(|| pack_tiles(w, h, &tiles));
        CallLayout {
            tiles: keys.into_iter().zip(rects).collect(),
            people,
            strip_works,
        }
    }
}

/// The largest whole-pixel rectangle of this shape in `width` by `height`.
fn fit(width: f32, height: f32, aspect: f32) -> (f32, f32) {
    if width / height > aspect {
        ((height * aspect).floor(), height)
    } else {
        (width, (width / aspect).floor())
    }
}

/// The tile `stage` large, the others in one centred row below it; `None`
/// when either would be too small.
fn stage_layout(
    width: f32,
    height: f32,
    tiles: &[PackTile],
    stage: usize,
) -> Option<Vec<PackRect>> {
    let (inner, h) = (width.floor() - PAD * 2.0, height.floor() - PAD * 2.0);
    #[expect(clippy::cast_precision_loss, reason = "a few tiles")]
    let others = tiles.len().checked_sub(1)? as f32;
    let row = if others == 0.0 {
        0.0
    } else {
        (h * ROW_SHARE).round().clamp(ROW_MIN, ROW_MAX)
    };
    let tile = if others == 0.0 {
        0.0
    } else {
        let room = (inner - (others - 1.0) * STAGE_GAP) / others;
        (row * WIDE).min(room).floor()
    };
    // Narrow tiles are lower too, and leave the rest to the stage.
    let row = row.min((tile / WIDE).ceil());
    let area = if others == 0.0 {
        h
    } else {
        h - row - STAGE_GAP
    };
    if !(inner > 0.0 && area >= MIN_MAIN) || (others > 0.0 && tile < ROW_TILE_MIN) {
        return None;
    }
    let (big_w, big_h) = fit(inner, area, tiles.get(stage)?.aspect);
    let row_width = others * tile + (others - 1.0).max(0.0) * STAGE_GAP;
    let mut x = PAD + ((inner - row_width) / 2.0).floor();
    let rects = (0..tiles.len()).map(|i| {
        if i == stage {
            return PackRect {
                x: PAD + ((inner - big_w) / 2.0).floor(),
                y: PAD + ((area - big_h) / 2.0).floor(),
                width: big_w,
                height: big_h,
            };
        }
        let rect = PackRect {
            x,
            y: PAD + area + STAGE_GAP,
            width: tile,
            height: row,
        };
        x += tile + STAGE_GAP;
        rect
    });
    Some(rects.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: i64 = 1;

    fn uid(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn place(channel: i64) -> Option<(SessionId, ChannelId)> {
        Some((SessionId::new(1).unwrap(), ChannelId::new(channel).unwrap()))
    }

    fn person(n: i64, camera: bool, live: bool) -> CallPerson {
        CallPerson {
            user: uid(n),
            name: format!("p{n}").into(),
            avatar: None,
            me: n == ME,
            speaking: false,
            muted: false,
            deafened: false,
            camera,
            live,
            music: false,
            blocked: false,
        }
    }

    fn screen(n: i64) -> VideoSource {
        VideoSource {
            user: uid(n),
            kind: VideoKind::Screen,
        }
    }

    fn camera(n: i64) -> VideoSource {
        VideoSource {
            user: uid(n),
            kind: VideoKind::Camera,
        }
    }

    /// Me, one with camera and screen, one with a camera, one with neither.
    fn grid() -> CallGrid {
        let mut g = CallGrid::new();
        g.set_people(place(10), people());
        g
    }

    fn people() -> Vec<CallPerson> {
        vec![
            person(ME, true, false),
            person(2, true, true),
            person(3, true, false),
            person(4, false, false),
        ]
    }

    fn keys(g: &CallGrid, w: f32, h: f32) -> Vec<TileKey> {
        g.layout(w, h).tiles.into_iter().map(|(k, _)| k).collect()
    }

    #[test]
    fn a_screen_waits_for_the_user_and_a_camera_plays() {
        let mut g = grid();
        assert!(!g.plays(screen(2)));
        assert!(g.plays(camera(2)) && g.plays(camera(ME)));
        assert!(g.play(screen(2), true));
        assert!(!g.play(screen(2), true), "twice is once");
        assert_eq!(g.watched(), [uid(2)]);
        // A share that ends is forgotten after a while; a camera's Stop is
        // not.
        g.play(camera(3), false);
        let mut off = people();
        off[1].live = false;
        off[2].camera = false;
        g.set_people(place(10), off);
        assert!(g.let_go(g.endings()).is_some());
        assert!(g.watched().is_empty());
        g.set_people(place(10), people());
        assert!(!g.plays(screen(2)) && !g.plays(camera(3)));
        // Until its owner leaves.
        g.set_people(place(10), people()[..2].to_vec());
        g.set_people(place(10), people());
        assert!(g.plays(camera(3)));
    }

    fn watching(user: i64, screens: &[i64], music: Option<i64>) -> VoiceWatching {
        VoiceWatching {
            user_id: uid(user),
            user_ids: screens.iter().map(|n| uid(*n)).collect(),
            music_id: music.map(uid),
        }
    }

    #[test]
    fn music_has_a_tile_and_says_who_listens() {
        let names =
            |who: Vec<&CallPerson>| -> Vec<i64> { who.iter().map(|p| p.user.get()).collect() };
        let mut g = grid();
        let mut playing = people();
        for at in [0, 1, 3] {
            playing[at].music = true;
        }
        g.set_people(place(10), playing.clone());
        let l = keys(&g, 900.0, 600.0);
        assert!(!l.contains(&TileKey::Music(uid(ME))), "not the user's own");
        assert!(l.contains(&TileKey::Music(uid(2))) && l.contains(&TileKey::Music(uid(4))));

        assert!(
            !g.listen(Some(uid(3))) && !g.listen(Some(uid(ME))),
            "no music"
        );
        assert!(g.listen(Some(uid(4))) && !g.listen(Some(uid(4))));
        assert!(g.set_others([watching(3, &[2], Some(4)), watching(9, &[2], None)].into()));
        g.play(screen(2), true);
        assert_eq!(names(g.listeners(uid(4))), [ME, 3]);
        assert_eq!(names(g.viewers(uid(2))), [ME, 3], "9 is not in the call");
        assert!(g.listeners(uid(2)).is_empty());

        // The music stops for a moment: the user still listens.
        g.set_people(place(10), people());
        assert_eq!((g.listening(), g.hears()), (Some(uid(4)), None));
        g.set_people(place(10), playing);
        assert_eq!(g.hears().map(|p| p.user), Some(uid(4)));
        g.set_people(place(10), people()[..3].to_vec());
        assert_eq!(g.listening(), None, "gone");
    }

    #[test]
    fn music_alone_is_a_tile_beside_the_people() {
        let mut g = CallGrid::new();
        let mut two = vec![person(ME, false, false), person(2, false, false)];
        two[1].music = true;
        g.set_people(place(10), two);
        let l = g.layout(900.0, 600.0);
        assert_eq!(l.tiles[0].0, TileKey::Music(uid(2)));
        assert!(matches!(l.people, PeoplePlace::Strip { .. }));
    }

    #[test]
    fn cameras_wait_for_a_click_when_they_do_not_play_by_themselves() {
        let mut g = grid();
        g.set_choices(CallViewChoices {
            auto_play: false,
            ..CallViewChoices::default()
        });
        assert!(!g.plays(camera(2)) && g.plays(camera(ME)));
        g.play(camera(2), true);
        assert!(g.plays(camera(2)) && !g.plays(camera(3)));
        g.play(camera(2), false);
        assert!(!g.plays(camera(2)));
    }

    /// Whom the user blocked shows no picture by itself; a click still does.
    #[test]
    fn a_blocked_persons_camera_waits_for_a_click() {
        let mut g = grid();
        assert!(g.plays(camera(2)) && g.plays(camera(3)));
        let mut people = g.people().to_vec();
        for p in &mut people {
            p.blocked = p.user == uid(2);
        }
        g.set_people(place(10), people.clone());
        assert!(!g.plays(camera(2)) && g.plays(camera(3)));
        assert!(g.play(camera(2), true) && g.plays(camera(2)));
        assert!(g.play(camera(2), false) && !g.plays(camera(2)));
        // Unblocked, it plays unless the user stopped it.
        assert!(g.play(camera(2), true));
        people.iter_mut().for_each(|p| p.blocked = false);
        g.set_people(place(10), people);
        assert!(g.plays(camera(2)));
    }

    #[test]
    fn the_stage_gives_the_earlier_arrangement_back() {
        let mut g = grid();
        g.set_size(camera(3), TileSize::Large);
        g.toggle_pin(camera(2));
        assert_eq!(g.size(camera(2)), TileSize::Large);

        g.set_stage(Some(screen(2)));
        assert_eq!(g.stage(), Some(screen(2)));
        assert!(g.pinned(screen(2)) && !g.pinned(camera(2)));
        assert_eq!(g.size(camera(3)), TileSize::Small);
        // A choice made meanwhile is kept, also after.
        g.set_size(camera(ME), TileSize::Large);
        assert_eq!(g.size(camera(ME)), TileSize::Large);
        g.set_stage(None);
        assert!(g.pinned(camera(2)) && !g.pinned(screen(2)));
        assert_eq!(g.size(camera(3)), TileSize::Large);
        assert_eq!(g.size(camera(ME)), TileSize::Large);
        assert_eq!(g.size(screen(2)), TileSize::Large, "as every screen");
    }

    #[test]
    fn a_size_an_unpin_a_stop_or_the_end_of_the_tile_ends_the_stage() {
        let mut g = grid();
        g.set_stage(Some(camera(2)));
        g.set_size(camera(2), TileSize::Small);
        assert_eq!((g.stage(), g.size(camera(2))), (None, TileSize::Small));
        g.set_stage(Some(camera(2)));
        g.toggle_pin(camera(2));
        assert!(g.stage().is_none() && !g.pinned(camera(2)));
        g.set_stage(Some(camera(2)));
        g.play(camera(2), false);
        assert_eq!(g.stage(), None);
        g.set_stage(Some(screen(2)));
        g.set_people(place(10), people()[2..].to_vec());
        assert_eq!(g.stage(), None);
    }

    #[test]
    fn the_stage_button_takes_a_watched_screen_first() {
        let mut g = grid();
        assert_eq!(g.stage_candidate(), Some(camera(2)));
        g.play(screen(2), true);
        assert_eq!(g.stage_candidate(), Some(screen(2)));
        g.set_people(
            place(10),
            vec![person(ME, true, false), person(2, false, true)],
        );
        g.play(screen(2), false);
        assert_eq!(g.stage_candidate(), Some(camera(ME)));
        g.set_people(
            place(10),
            vec![person(ME, false, false), person(2, false, true)],
        );
        assert_eq!(g.stage_candidate(), None);
    }

    #[test]
    fn people_are_cards_a_strip_or_tiles_among_the_others() {
        let mut g = CallGrid::new();
        assert_eq!(g.layout(900.0, 600.0).people, PeoplePlace::Hidden);
        g.set_people(
            place(10),
            vec![person(ME, false, false), person(2, false, false)],
        );
        let l = g.layout(900.0, 600.0);
        assert_eq!(
            (l.people, l.tiles.len(), l.strip_works),
            (PeoplePlace::Cards, 0, false)
        );

        let g0 = grid();
        let below = g0.layout(900.0, 600.0);
        let PeoplePlace::Strip { area, side: false } = below.people else {
            panic!("{below:?}");
        };
        assert_eq!(
            (area.y, area.width, area.height),
            (504.0, 900.0, BOTTOM_STRIP)
        );
        assert_eq!(below.tiles.len(), 4);
        assert!(below.tiles.iter().all(|(_, r)| r.y + r.height <= 504.0));
        let beside = g0.layout(1500.0, 500.0);
        let PeoplePlace::Strip { area, side: true } = beside.people else {
            panic!("{beside:?}");
        };
        assert_eq!(
            (area.x, area.width, area.height),
            (1300.0, SIDE_STRIP, 500.0)
        );

        // No room for a strip.
        let tight = g0.layout(500.0, 270.0);
        assert_eq!(
            (tight.people, tight.strip_works),
            (PeoplePlace::Hidden, false)
        );
        assert_eq!(tight.tiles.last().unwrap().0, TileKey::Person(uid(4)));
    }

    #[test]
    fn the_view_menu_hides_people_and_the_own_camera() {
        let mut g = grid();
        let all = CallViewChoices::default();
        g.set_choices(CallViewChoices {
            strip: false,
            ..all
        });
        let l = g.layout(900.0, 600.0);
        assert_eq!((l.people, l.strip_works), (PeoplePlace::Hidden, true));
        g.set_choices(CallViewChoices {
            people: false,
            ..all
        });
        let l = g.layout(900.0, 600.0);
        assert_eq!((l.people, l.strip_works), (PeoplePlace::Hidden, false));
        g.set_choices(CallViewChoices {
            self_camera: false,
            ..all
        });
        assert!(!keys(&g, 900.0, 600.0).contains(&TileKey::Video(camera(ME))));
        // Without a tile I am one of the people without video.
        assert!(g.without_video().any(|p| p.me));
    }

    #[test]
    fn the_stage_is_large_over_a_centred_row() {
        let mut g = grid();
        g.set_choices(CallViewChoices {
            people: false,
            ..CallViewChoices::default()
        });
        g.set_stage(Some(screen(2)));
        let l = g.layout(900.0, 640.0);
        let rect = |k: TileKey| l.tiles.iter().find(|(t, _)| *t == k).unwrap().1;
        let big = rect(TileKey::Video(screen(2)));
        let row: Vec<PackRect> = [ME, 2, 3].map(|n| rect(TileKey::Video(camera(n)))).to_vec();
        assert!(big.width > 800.0 || big.height > 450.0, "{big:?}");
        assert!(
            row.iter()
                .all(|r| r.y == row[0].y && r.y >= big.y + big.height)
        );
        let (left, right) = (row[0].x, 900.0 - row[2].x - row[2].width);
        assert!((left - right).abs() <= 1.0);
        // The people without video stand in that row too, while it has room.
        g.set_choices(CallViewChoices::default());
        let l = g.layout(900.0, 640.0);
        assert_eq!((l.people, l.strip_works), (PeoplePlace::Hidden, true));
        assert_eq!(l.tiles.last().unwrap().0, TileKey::Person(uid(4)));
        let me = TileKey::Video(camera(ME));
        let mine = l.tiles.iter().find(|(t, _)| *t == me).unwrap().1;
        assert_eq!(l.tiles.last().unwrap().1.y, mine.y);
        let narrow = g.layout(380.0, 640.0);
        assert!(matches!(narrow.people, PeoplePlace::Strip { .. }));
        // Too low for a stage: the packer still places every video.
        let low = g.layout(900.0, 250.0);
        assert_eq!(low.tiles.len(), 4);
        assert!(matches!(low.people, PeoplePlace::Strip { side: true, .. }));
    }

    #[test]
    fn a_pin_comes_first_and_a_shape_moves_the_tiles_only_when_it_differs() {
        let mut g = grid();
        g.toggle_pin(camera(3));
        assert_eq!(keys(&g, 900.0, 600.0)[0], TileKey::Video(camera(3)));
        assert!(!g.set_shape(camera(3), 1920, 1080));
        assert!(g.set_shape(camera(3), 640, 480));
        assert!(!g.set_shape(camera(3), 641, 480));
        assert!(!g.set_shape(camera(9), 640, 480), "not in the call");
    }

    #[test]
    fn a_popped_out_video_plays_and_comes_back_when_it_ends() {
        let mut g = grid();
        g.set_stage(Some(screen(2)));
        assert!(g.pop_out(screen(2), true));
        assert_eq!((g.stage(), g.watched()), (None, vec![uid(2)]));
        assert_eq!(g.size(screen(2)), TileSize::Small);
        g.set_stage(Some(screen(2)));
        assert_eq!(g.stage(), None, "it is not here");
        assert_ne!(g.stage_candidate(), Some(screen(2)));
        assert!(!g.pop_out(screen(9), true), "not in the call");
        g.play(screen(2), false);
        assert!(!g.popped(screen(2)));
        g.pop_out(camera(3), true);
        g.set_people(place(10), vec![person(ME, false, false)]);
        assert_eq!(g.pop_outs().count(), 0, "they left");
    }

    /// Somebody shares again within a moment, with another source or with the
    /// sound: who watched goes on watching, where they did.
    #[test]
    fn a_watched_screen_that_is_shared_again_goes_on() {
        let mut g = grid();
        let mut off = people();
        off[1].live = false;
        g.pop_out(screen(2), true);
        assert!(g.set_people(place(10), off.clone()));
        let first = g.endings();
        assert_eq!(g.ended(screen(2)).map(|p| p.user), Some(uid(2)));
        assert!(g.popped(screen(2)) && g.plays(screen(2)));
        assert_eq!(g.watched(), [uid(2)]);
        g.set_people(place(10), people());
        assert!(g.ended(screen(2)).is_none());
        assert!(g.let_go(first).is_none(), "it came back in time");
        assert!(g.popped(screen(2)) && g.plays(screen(2)));

        // Its owner leaves and does not come back.
        g.set_people(place(10), vec![person(ME, false, false)]);
        let over = g.let_go(g.endings()).unwrap();
        assert_eq!((over.source, over.popped), (screen(2), true));
        assert_eq!(&*over.who.name, "p2");
        assert_eq!((g.videos().count(), g.watched()), (0, vec![]));

        // One that nobody watched goes at once, and so does one the user
        // stops watching meanwhile.
        g.set_people(place(10), people());
        g.set_people(place(10), off.clone());
        assert!(!g.videos().any(|v| v == screen(2)));
        g.set_people(place(10), people());
        g.play(screen(2), true);
        g.set_people(place(10), off);
        assert!(g.play(screen(2), false));
        assert!(!g.videos().any(|v| v == screen(2)));
    }

    #[test]
    fn the_calls_window_goes_along_and_ends_with_the_call() {
        let mut g = grid();
        assert!(g.set_out(true));
        g.set_people(place(11), people());
        assert!(g.out());
        g.set_people(None, Vec::new());
        assert!(!g.out() && !g.set_out(true));
    }

    #[test]
    fn another_call_starts_anew_but_the_choices_stay() {
        let mut g = grid();
        let choices = CallViewChoices {
            chat: false,
            ..CallViewChoices::default()
        };
        g.set_choices(choices);
        g.play(screen(2), true);
        g.toggle_pin(camera(2));
        assert!(g.set_people(place(11), people()));
        assert!(!g.plays(screen(2)) && !g.pinned(camera(2)));
        assert_eq!(g.choices(), choices);
        // A name that is not known for a moment stays.
        let mut nameless = people();
        nameless[1].name = "".into();
        assert!(!g.set_people(place(11), nameless));
        assert_eq!(&*g.person(uid(2)).unwrap().name, "p2");
    }
}
