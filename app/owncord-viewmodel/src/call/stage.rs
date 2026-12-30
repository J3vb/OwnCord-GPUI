//! Where the call's tiles stand (UI-68, UI-70): the grid, the strip of people
//! and the stage.
//!
//! The rules follow the current client (J3vb/OwnCord
//! `Client/src/features/voice/videoGrid/`, AGPL-3.0): the stage is a tile in
//! focus with the others small below it, and people without video sit in a
//! strip while a video shows, and as cards when none does. Pure: no GPUI.

use std::collections::HashSet;

use owncord_client::types::{UserId, VideoKind, VideoSource};

use super::grid::{CallGrid, CallPerson, Focus};

use crate::call::tile_pack::{PAD, PackRect, PackTile, TileSize, pack_tiles};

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
pub(super) const WIDE: f32 = 16.0 / 9.0;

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
pub(super) const ASPECT_SLACK: f32 = 0.02;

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
    /// The tile on the stage stands over the others.
    pub staged: bool,
    /// A strip is possible here, open or not: the People button works.
    pub strip_works: bool,
}

impl CallGrid {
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
                staged: false,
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
                    staged: true,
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
        let over = staged(&keys).and_then(|stage| stage_layout(w, h, &tiles, stage));
        let staged = over.is_some();
        let rects = over.unwrap_or_else(|| pack_tiles(w, h, &tiles));
        CallLayout {
            tiles: keys.into_iter().zip(rects).collect(),
            people,
            staged,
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
