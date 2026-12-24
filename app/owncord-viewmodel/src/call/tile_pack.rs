//! Packs video tiles into a rectangle by the shape of their pictures and a
//! size per tile. Ported from J3vb/OwnCord
//! `Client/src/features/voice/videoGrid/packLayout.ts` (AGPL-3.0).
//!
//! Large tiles (and pinned ones) form the top band; the rest form a second
//! one below or beside it. Each band is packed in rows. Of the layouts tried
//! the one that shows the most picture wins.

/// Space between two tiles, in pixels.
pub const GAP: f32 = 4.0;

/// Space between the tiles and the edge, in pixels.
pub const PAD: f32 = 8.0;

/// How large a tile is next to the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum TileSize {
    /// Smaller than the medium ones next to a large tile.
    Small,
    /// As everyone.
    #[default]
    Medium,
    /// In the top band.
    Large,
}

/// A tile to place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PackTile {
    /// Width over height of its picture.
    pub aspect: f32,
    /// Its size.
    pub size: TileSize,
    /// Pinned: counts as large, before the others.
    pub pinned: bool,
}

/// Where a tile goes, in whole pixels. A width of 0: no room for it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PackRect {
    /// From the left.
    pub x: f32,
    /// From the top.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

impl PackRect {
    fn area(&self) -> f32 {
        self.width * self.height
    }
}

const DEFAULT_ASPECT: f32 = 16.0 / 9.0;

const MIN_ASPECT: f32 = 0.25;

const MAX_ASPECT: f32 = 8.0;

/// Share of the space the top band may take, tried from first to last.
const SPLITS: [f32; 11] = [0.4, 0.45, 0.5, 0.55, 0.6, 0.65, 0.7, 0.75, 0.8, 0.85, 0.9];

/// The scale of a small tile next to a medium one in the second band.
const SMALL_SCALE: f32 = 0.6;

/// A lower tier ends a little under the smallest tile of the one above.
const TIER_MARGIN: f32 = 0.97;

/// Rounding noise that must not cost a pixel.
const EPSILON: f32 = 1e-3;

#[derive(Debug, Clone, Copy)]
struct Item {
    /// Position of the tile in the input.
    index: usize,
    aspect: f32,
    scale: f32,
    rank: TileSize,
}

impl Item {
    /// Its share of the width of a row.
    fn weight(&self) -> f32 {
        self.scale * self.aspect
    }
}

#[derive(Debug, Clone, Copy)]
struct Placed {
    item: Item,
    rect: PackRect,
}

struct Band {
    placed: Vec<Placed>,
    width: f32,
    height: f32,
}

impl Band {
    fn shifted(self, dx: f32, dy: f32) -> impl Iterator<Item = Placed> {
        self.placed.into_iter().map(move |mut p| {
            p.rect.x += dx;
            p.rect.y += dy;
            p
        })
    }
}

/// How a number of rows would fall, measured without placing the tiles.
struct RowPlan {
    /// The end of each row in the items.
    ends: Vec<usize>,
    /// Height of a tile of scale 1 in each row, before `shrink`.
    heights: Vec<f32>,
    /// Makes the rows fit the band's height.
    shrink: f32,
    /// How much picture it shows.
    area: f32,
}

/// The end of each of `rows` balanced runs of `items`.
fn row_ends(items: &[Item], rows: usize) -> Vec<usize> {
    #[expect(clippy::cast_precision_loss, reason = "few tiles")]
    let count = |n: usize| n as f32;
    let target = items.iter().map(Item::weight).sum::<f32>() / count(rows);
    let mut ends = Vec::with_capacity(rows);
    let mut taken = 0.0;
    let mut at = 0;
    for row in 1..rows {
        taken += items[at].weight();
        at += 1;
        while items.len() - at > rows - row
            && taken + items[at].weight() / 2.0 < target * count(row)
        {
            taken += items[at].weight();
            at += 1;
        }
        ends.push(at);
    }
    ends.push(items.len());
    ends
}

/// The rows as slices of `items`.
fn rows_of<'a>(items: &'a [Item], ends: &'a [usize]) -> impl Iterator<Item = &'a [Item]> {
    let starts = std::iter::once(0).chain(ends.iter().copied());
    starts.zip(ends).map(|(from, &to)| &items[from..to])
}

fn largest(row: &[Item]) -> f32 {
    row.iter().map(|i| i.scale).fold(0.0, f32::max)
}

/// The room `gap`s leave between `count` things in `span`.
fn without_gaps(span: f32, count: usize) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "few tiles")]
    let gaps = count.saturating_sub(1) as f32;
    span - GAP * gaps
}

fn plan(items: &[Item], rows: usize, width: f32, height: f32) -> Option<RowPlan> {
    let room = without_gaps(height, rows);
    if room <= 0.0 {
        return None;
    }
    let ends = row_ends(items, rows);
    let mut heights = Vec::with_capacity(rows);
    // The tallest row of full tiles.
    let mut full: f32 = 0.0;
    for row in rows_of(items, &ends) {
        let wide = without_gaps(width, row.len());
        if wide <= 0.0 {
            return None;
        }
        let unit = wide / row.iter().map(Item::weight).sum::<f32>();
        if row.iter().all(|i| i.scale >= 1.0) {
            full = full.max(unit);
        }
        heights.push(unit);
    }
    let (mut sum, mut area) = (0.0, 0.0);
    for (row, unit) in rows_of(items, &ends).zip(&mut heights) {
        let scale = largest(row);
        // A row of shrunken tiles only does not outgrow the full ones.
        if full > 0.0 && scale < 1.0 {
            *unit = unit.min(full);
        }
        sum += *unit * scale;
        area += *unit * *unit * row.iter().map(|i| i.scale * i.weight()).sum::<f32>();
    }
    let shrink = (room / sum).min(1.0);
    Some(RowPlan {
        ends,
        heights,
        shrink,
        area: area * shrink * shrink,
    })
}

/// Places the tiles, the rows centred in a band as wide as the widest.
fn place(items: &[Item], plan: &RowPlan) -> Band {
    let mut placed: Vec<Placed> = Vec::with_capacity(items.len());
    let mut widths = Vec::with_capacity(plan.ends.len());
    let mut y = 0.0;
    for (row, unit) in rows_of(items, &plan.ends).zip(&plan.heights) {
        let unit = unit * plan.shrink;
        let tall = unit * largest(row);
        let mut x = 0.0;
        for item in row {
            let height = item.scale * unit;
            let width = height * item.aspect;
            let rect = PackRect {
                x,
                y: y + (tall - height) / 2.0,
                width,
                height,
            };
            placed.push(Placed { item: *item, rect });
            x += width + GAP;
        }
        widths.push(x - GAP);
        y += tall + GAP;
    }
    let width = widths.iter().copied().fold(0.0, f32::max);
    let starts = std::iter::once(0).chain(plan.ends.iter().copied());
    for ((from, &to), row) in starts.zip(&plan.ends).zip(&widths) {
        for p in &mut placed[from..to] {
            p.rect.x += (width - row) / 2.0;
        }
    }
    Band {
        placed,
        width,
        height: y - GAP,
    }
}

/// The number of rows that shows the most of `items` in the space.
fn pack_band(items: &[Item], width: f32, height: f32) -> Option<Band> {
    let mut best: Option<RowPlan> = None;
    for plan in (1..=items.len()).filter_map(|rows| plan(items, rows, width, height)) {
        if best.as_ref().is_none_or(|b| plan.area > b.area) {
            best = Some(plan);
        }
    }
    best.map(|plan| place(items, &plan))
}

/// Shrinks lower tiers about their centre, so that none is larger than the
/// smallest tile above it. `fit` answers the size to take for a tile of
/// this shape and this most area.
fn order_tiers(
    placed: &mut [Placed],
    margin: f32,
    fit: impl Fn(&PackRect, f32, f32) -> (f32, f32),
    centre: impl Fn(f32) -> f32,
) {
    let mut most = f32::INFINITY;
    for rank in [TileSize::Large, TileSize::Medium, TileSize::Small] {
        let mut least = f32::INFINITY;
        for Placed { item, rect } in placed.iter_mut().filter(|p| p.item.rank == rank) {
            if rect.area() > most {
                let (width, height) = fit(rect, item.aspect, most);
                rect.x += centre(rect.width - width);
                rect.y += centre(rect.height - height);
                (rect.width, rect.height) = (width, height);
            }
            least = least.min(rect.area());
        }
        most = most.min(least * margin);
    }
}

/// The two bands above each other (`below`) or side by side, centred.
fn compose(
    (top, rest): (&[Item], &[Item]),
    (width, height): (f32, f32),
    below: bool,
    split: f32,
) -> Option<Vec<Placed>> {
    let span = if below { height } else { width } - GAP;
    let (first, second) = (span * split, span - span * split);
    let pack = |items, span| {
        if below {
            pack_band(items, width, span)
        } else {
            pack_band(items, span, height)
        }
    };
    let (top, rest) = (pack(top, first)?, pack(rest, second)?);
    let middle = |room: f32, used: f32| (room - used) / 2.0;
    let mut out = Vec::with_capacity(top.placed.len() + rest.placed.len());
    if below {
        let y = middle(height, top.height + GAP + rest.height);
        let next = y + top.height + GAP;
        let (at, rest_at) = (middle(width, top.width), middle(width, rest.width));
        out.extend(top.shifted(at, y));
        out.extend(rest.shifted(rest_at, next));
    } else {
        let x = middle(width, top.width + GAP + rest.width);
        let next = x + top.width + GAP;
        let (at, rest_at) = (middle(height, top.height), middle(height, rest.height));
        out.extend(top.shifted(x, at));
        out.extend(rest.shifted(next, rest_at));
    }
    Some(out)
}

/// The top tier and the rest, each in stable order.
fn tiers(tiles: &[PackTile]) -> (Vec<Item>, Vec<Item>) {
    let rank = |t: &PackTile| if t.pinned { TileSize::Large } else { t.size };
    let mut order: Vec<(usize, &PackTile)> = tiles.iter().enumerate().collect();
    order.sort_by_key(|(_, t)| std::cmp::Reverse((rank(t), t.pinned)));
    let first = order.first().map_or(TileSize::Small, |(_, t)| rank(t));
    let shrink = first == TileSize::Large && order.iter().any(|(_, t)| rank(t) == TileSize::Medium);
    order
        .into_iter()
        .map(|(index, t)| Item {
            index,
            aspect: if t.aspect.is_finite() && t.aspect > 0.0 {
                t.aspect.clamp(MIN_ASPECT, MAX_ASPECT)
            } else {
                DEFAULT_ASPECT
            },
            scale: if shrink && rank(t) == TileSize::Small {
                SMALL_SCALE
            } else {
                1.0
            },
            rank: rank(t),
        })
        .partition(|i| i.rank == first)
}

/// Every layout worth comparing in the space.
fn layouts(top: &[Item], rest: &[Item], width: f32, height: f32) -> Vec<Vec<Placed>> {
    if rest.is_empty() {
        return one_band(top, width, height).into_iter().collect();
    }
    if width <= GAP || height <= GAP {
        return Vec::new();
    }
    SPLITS
        .iter()
        .flat_map(|split| [(split, true), (split, false)])
        .filter_map(|(split, below)| compose((top, rest), (width, height), below, *split))
        .collect()
}

fn one_band(items: &[Item], width: f32, height: f32) -> Option<Vec<Placed>> {
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let band = pack_band(items, width, height)?;
    let (x, y) = ((width - band.width) / 2.0, (height - band.height) / 2.0);
    Some(band.shifted(x, y).collect())
}

/// Last resort: every tile in one band, at one size.
fn all_equal(top: Vec<Item>, rest: Vec<Item>, width: f32, height: f32) -> Vec<Placed> {
    let mut all: Vec<Item> = top.into_iter().chain(rest).collect();
    for item in &mut all {
        item.scale = 1.0;
        item.rank = TileSize::Small;
    }
    all.sort_by_key(|i| i.index);
    one_band(&all, width, height).unwrap_or_default()
}

/// Whole pixels. The edges go inward, so a gap never gets smaller.
fn snap(rect: &PackRect, aspect: f32) -> PackRect {
    let (left, top) = (rect.x + PAD, rect.y + PAD);
    let (x, y) = ((left - EPSILON).ceil(), (top - EPSILON).ceil());
    let width = ((left + rect.width + EPSILON).floor() - x).max(0.0);
    let height = ((top + rect.height + EPSILON).floor() - y).max(0.0);
    let by_width = (width / aspect + EPSILON).floor();
    if by_width <= height {
        return PackRect {
            x,
            y,
            width,
            height: by_width,
        };
    }
    let narrower = (height * aspect + EPSILON).floor();
    PackRect {
        x: x + ((width - narrower) / 2.0).floor(),
        y,
        width: narrower,
        height,
    }
}

/// The largest whole-pixel size of this shape within an area of `most`.
fn whole_within(aspect: f32, most: f32) -> (f32, f32) {
    let mut width = (most * aspect).sqrt().floor();
    let mut height = (width / aspect).floor();
    while width > 0.0 && width * height > most {
        width -= 1.0;
        height = (width / aspect).floor();
    }
    if width > 0.0 {
        (width, height)
    } else {
        (0.0, 0.0)
    }
}

/// Places every tile in `width` by `height`, each in the shape of its
/// picture, with [`PAD`] around them and [`GAP`] between them. One rectangle
/// per tile, in the order of `tiles`; none for a space that is no size.
#[must_use]
pub fn pack_tiles(width: f32, height: f32, tiles: &[PackTile]) -> Vec<PackRect> {
    let room = |size: f32| size.is_finite() && size > 0.0;
    if !room(width) || !room(height) {
        return Vec::new();
    }
    let (top, rest) = tiers(tiles);
    let (width, height) = (width - PAD * 2.0, height - PAD * 2.0);
    let mut best = Vec::new();
    let mut shown = -1.0;
    for mut layout in layouts(&top, &rest, width, height) {
        let shrunk = |rect: &PackRect, _: f32, most: f32| {
            let by = (most / rect.area()).sqrt();
            (rect.width * by, rect.height * by)
        };
        order_tiers(&mut layout, TIER_MARGIN, shrunk, |spare| spare / 2.0);
        let area: f32 = layout.iter().map(|p| p.rect.area()).sum();
        if area > shown {
            (best, shown) = (layout, area);
        }
    }
    if best.is_empty() {
        best = all_equal(top, rest, width, height);
    }
    for p in &mut best {
        p.rect = snap(&p.rect, p.item.aspect);
    }
    let whole = |_: &PackRect, aspect: f32, most: f32| whole_within(aspect, most);
    order_tiers(&mut best, 1.0, whole, |spare| (spare / 2.0).floor());
    let mut out = vec![PackRect::default(); tiles.len()];
    for p in best {
        out[p.item.index] = p.rect;
    }
    out
}

#[cfg(test)]
mod tests;
