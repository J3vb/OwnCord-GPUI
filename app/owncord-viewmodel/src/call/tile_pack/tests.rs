//! Tests of `tile_pack`.

use proptest::prelude::*;

use super::*;

const WIDE: f32 = 16.0 / 9.0;

fn tile(aspect: f32, size: TileSize) -> PackTile {
    PackTile {
        aspect,
        size,
        pinned: false,
    }
}

fn rank(t: &PackTile) -> TileSize {
    if t.pinned { TileSize::Large } else { t.size }
}

/// The larger of the gaps between two rectangles along x and along y.
fn separation(a: &PackRect, b: &PackRect) -> f32 {
    let dx = (b.x - (a.x + a.width)).max(a.x - (b.x + b.width));
    let dy = (b.y - (a.y + a.height)).max(a.y - (b.y + b.height));
    dx.max(dy)
}

#[test]
fn one_tile_fills_the_space_in_its_own_shape() {
    let r = pack_tiles(1920.0, 1080.0, &[tile(WIDE, TileSize::Large)])[0];
    assert!(r.width >= 1880.0 && r.height >= 1060.0, "{r:?}");
    let ultrawide = pack_tiles(5120.0, 1440.0, &[tile(WIDE, TileSize::Large)])[0];
    assert!(ultrawide.height >= 1420.0 && ultrawide.width < 2600.0);
    assert!(ultrawide.x > 1000.0, "centred");
    let portrait = pack_tiles(1920.0, 1080.0, &[tile(9.0 / 16.0, TileSize::Large)])[0];
    assert!(portrait.height >= 1060.0);
    assert!(portrait.width < portrait.height / 1.7);
}

#[test]
fn medium_tiles_go_beside_a_large_one_on_a_wide_window() {
    let mut tiles = vec![tile(WIDE, TileSize::Medium); 4];
    tiles[0].size = TileSize::Large;
    let rects = pack_tiles(3440.0, 1440.0, &tiles);
    for r in &rects[1..] {
        assert!(r.x >= rects[0].x + rects[0].width);
    }
}

#[test]
fn a_pinned_small_tile_counts_as_large() {
    let mut pinned = tile(WIDE, TileSize::Small);
    pinned.pinned = true;
    let rects = pack_tiles(1920.0, 1080.0, &[tile(WIDE, TileSize::Medium), pinned]);
    assert!(rects[1].area() > rects[0].area());
}

#[test]
fn small_tiles_are_smaller_than_medium_ones_next_to_a_large() {
    use TileSize::{Large, Medium, Small};
    let tiles = [Large, Medium, Medium, Small, Small].map(|s| tile(WIDE, s));
    let rects = pack_tiles(5120.0, 1440.0, &tiles);
    assert!(rects[3].width < rects[1].width * 0.8);
    assert!(rects[3].area() < rects[1].area() * 0.6);
}

#[test]
fn equal_tiles_get_equal_rectangles() {
    let rects = pack_tiles(1920.0, 1080.0, &[tile(WIDE, TileSize::Medium); 4]);
    assert!(rects[0].width > 800.0);
    for r in &rects {
        assert_eq!((r.width, r.height), (rects[0].width, rects[0].height));
    }
}

#[test]
fn no_tiles_or_a_space_that_is_no_size_gives_nothing() {
    let one = [tile(WIDE, TileSize::Large)];
    assert!(pack_tiles(1920.0, 1080.0, &[]).is_empty());
    for (w, h) in [
        (0.0, 1080.0),
        (1920.0, -5.0),
        (f32::NAN, 1080.0),
        (f32::INFINITY, 1080.0),
        (1920.0, f32::INFINITY),
    ] {
        assert!(pack_tiles(w, h, &one).is_empty(), "{w} x {h}");
    }
}

#[test]
fn a_tight_space_takes_one_band_or_shows_nothing() {
    let tiles = [tile(WIDE, TileSize::Large), tile(WIDE, TileSize::Small)];
    let rects = pack_tiles(20.0, 60.0, &tiles);
    assert!(rects[0].width > 0.0);
    assert_eq!(rects[0].area(), rects[1].area());
    for (w, h) in [(20.0, 20.0), (16.0, 400.0)] {
        let rects = pack_tiles(w, h, &tiles);
        assert_eq!(rects.len(), 2);
        assert!(rects.iter().all(|r| r.width == 0.0), "{w} x {h}");
    }
}

#[test]
fn bad_shapes_become_16_by_9_and_extreme_ones_are_clamped() {
    let tiles =
        [f32::NAN, -3.0, f32::INFINITY, 100.0, 0.001].map(|aspect| tile(aspect, TileSize::Medium));
    let rects = pack_tiles(1600.0, 900.0, &tiles);
    let shape = |r: &PackRect| r.width / r.height;
    for r in &rects[..3] {
        assert!((shape(r) - WIDE).abs() < 0.1, "{r:?}");
    }
    assert!(shape(&rects[3]) <= 8.5);
    assert!(shape(&rects[4]) >= 0.24);
}

fn a_tile() -> impl Strategy<Value = PackTile> {
    let size = prop_oneof![
        Just(TileSize::Small),
        Just(TileSize::Medium),
        Just(TileSize::Large)
    ];
    (0.25_f32..8.0, size, any::<bool>()).prop_map(|(aspect, size, pinned)| PackTile {
        aspect,
        size,
        pinned,
    })
}

proptest! {
    #[test]
    fn tiles_stay_inside_apart_in_shape_and_in_tier_order(
        width in 200_u16..6000,
        height in 200_u16..3000,
        tiles in prop::collection::vec(a_tile(), 1..=20),
    ) {
        let (width, height) = (f32::from(width), f32::from(height));
        let rects = pack_tiles(width, height, &tiles);
        prop_assert_eq!(rects.len(), tiles.len());
        for (t, r) in tiles.iter().zip(&rects) {
            if r.width == 0.0 || r.height == 0.0 {
                continue;
            }
            prop_assert!(r.x >= PAD && r.y >= PAD, "{:?}", r);
            prop_assert!(r.x + r.width <= width - PAD, "{:?}", r);
            prop_assert!(r.y + r.height <= height - PAD, "{:?}", r);
            prop_assert_eq!((r.x + r.y + r.width + r.height).fract(), 0.0);
            let off = (r.height - r.width / t.aspect).abs();
            prop_assert!(off <= (1.0 / t.aspect).max(1.0) + r.height * 0.01, "{:?}", r);
        }
        for (i, a) in rects.iter().enumerate() {
            for (j, b) in rects.iter().enumerate() {
                if i < j && a.area() > 0.0 && b.area() > 0.0 {
                    prop_assert!(separation(a, b) >= GAP, "{:?} {:?}", a, b);
                }
                if rank(&tiles[i]) > rank(&tiles[j]) {
                    prop_assert!(b.area() <= a.area(), "{:?} {:?}", a, b);
                }
            }
        }
    }
}
