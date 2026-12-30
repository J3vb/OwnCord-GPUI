//! Where a message's pictures go (UI-18): one picture fits the text column
//! at most 420 x 320 px keeping its shape; 2 to 10 use the current client's
//! mosaic (`messages.css` `.msg-image-grid`: six columns, 4 px gaps, 140 px
//! rows, 200 px with two pictures).
//!
//! Pure: sizes in logical pixels, no GPUI.

use owncord_client::types::Attachment;

/// Widest picture block.
pub const MAX_WIDTH: f32 = 420.0;
/// Tallest single picture.
pub const MAX_HEIGHT: f32 = 320.0;
/// Most pictures in one mosaic; more start another mosaic below.
pub const MAX_TILES: usize = 10;
/// Gap between tiles.
pub const GAP: f32 = 4.0;
/// Box of a single picture whose size the server did not give.
const UNKNOWN: (f32, f32) = (320.0, 240.0);
const COLUMNS: usize = 6;
const ROW: f32 = 140.0;
const ROW_OF_TWO: f32 = 200.0;

/// One picture's place in its block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    /// Left edge from the block's left.
    pub x: f32,
    /// Top edge from the block's top.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// A block of 1 to [`MAX_TILES`] pictures.
#[derive(Debug, Clone, PartialEq)]
pub struct Mosaic {
    /// One per picture, in message order.
    pub tiles: Vec<Tile>,
    /// The block's width.
    pub width: f32,
    /// The block's height.
    pub height: f32,
    /// Whether tiles crop their picture to fill (a mosaic) or show all of it
    /// (a single picture).
    pub cover: bool,
}

/// The widest and tallest a video is drawn, as the current client.
const VIDEO: (f32, f32) = (400., 300.);
/// The narrowest, so the buttons on it have room.
const VIDEO_LEAST: f32 = 120.;

/// The box of a video: the clip's own shape within [`VIDEO`], and 16:9 where
/// the server gave no size. A very tall clip has black bars at its sides.
pub fn video_box(size: Option<(u32, u32)>) -> (f32, f32) {
    let (w, h) = size
        .filter(|&(w, h)| w > 0 && h > 0)
        .map_or((VIDEO.0, VIDEO.0 * 9. / 16.), |(w, h)| (w as f32, h as f32));
    let (wide, tall) = VIDEO;
    let scale = (wide / w).min(tall / h).min(1.);
    let width = (w * scale).round().max(VIDEO_LEAST);
    (width, (width * h / w).min(tall))
}

/// Whether the attachment is a type only the server's preview can show
/// (HEIC, HEIF, TIFF). A file it could not convert has no dimensions and
/// stays a plain file.
pub fn is_converted(a: &Attachment) -> bool {
    let mime = a.mime_type.as_deref().unwrap_or_default();
    a.width.is_some()
        && a.height.is_some()
        && matches!(
            mime.to_ascii_lowercase().as_str(),
            "image/heic" | "image/heif" | "image/tiff"
        )
}

/// The side of the box the server's previews fit.
const PREVIEW_SIDE: u32 = 800;
/// The largest side a preview is drawn at: past it the picture would look
/// soft, so the file itself is fetched.
const PREVIEW_DRAWN: u32 = 1000;

/// Whether a picture drawn `w` x `h` physical pixels large is fetched as the
/// server's preview (`/thumb`) rather than the whole file. `previews`: the
/// server scales pictures (`upload_policy.thumbnails`). The types are the
/// ones it scales, as OwnCord `attachmentServerFetch.ts` lists them.
pub fn takes_preview(a: &Attachment, previews: bool, (w, h): (u32, u32)) -> bool {
    let mime = a.mime_type.as_deref().unwrap_or_default();
    let scaled = matches!(
        mime.to_ascii_lowercase().as_str(),
        "image/jpeg" | "image/png" | "image/webp"
    );
    let big = (a.width.zip(a.height)).is_none_or(|(w, h)| w.max(h) > PREVIEW_SIDE);
    is_converted(a) || (previews && scaled && big && w.max(h) <= PREVIEW_DRAWN)
}

/// Whether the attachment shows as a picture: a type the client decodes
/// (IMG-1; the bytes are sniffed again before decoding), or one the server
/// converts.
pub fn is_picture(a: &Attachment) -> bool {
    let mime = a.mime_type.as_deref().unwrap_or_default();
    let ext = a
        .filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        mime.to_ascii_lowercase().as_str(),
        "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/webp"
    ) || is_converted(a)
        || (mime.is_empty() && matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp"))
}

/// The blocks for `sizes` (the server's width and height per picture, if
/// known) in a column `column` px wide.
pub fn layout(sizes: &[Option<(u32, u32)>], column: f32) -> Vec<Mosaic> {
    let width = column.clamp(1.0, MAX_WIDTH);
    sizes
        .chunks(MAX_TILES)
        .map(|chunk| match chunk {
            [one] => single(*one, width),
            many => grid(many.len(), width),
        })
        .collect()
}

fn single(size: Option<(u32, u32)>, column: f32) -> Mosaic {
    let (w, h) = size
        .filter(|&(w, h)| w > 0 && h > 0)
        .map_or(UNKNOWN, |(w, h)| (w as f32, h as f32));
    let scale = (column / w).min(MAX_HEIGHT / h).min(1.0);
    let (width, height) = ((w * scale).max(1.0), (h * scale).max(1.0));
    Mosaic {
        tiles: vec![Tile {
            x: 0.0,
            y: 0.0,
            width,
            height,
        }],
        width,
        height,
        cover: false,
    }
}

/// Column and row span of picture `i` of `n` (the client's CSS rules).
fn span(i: usize, n: usize) -> (usize, usize) {
    match (n, i) {
        (3, 0) => (3, 2),
        (2..=4, _) => (3, 1),
        (6 | 9, _) => (2, 1),
        (7 | 10, 0) => (6, 1),
        (7 | 10, _) => (2, 1),
        (_, 0 | 1) => (3, 1),
        _ => (2, 1),
    }
}

/// CSS grid auto-placement (row flow, not dense) of `n` items on six
/// columns.
fn grid(n: usize, width: f32) -> Mosaic {
    let row = if n == 2 { ROW_OF_TWO } else { ROW };
    let col = (width - GAP * (COLUMNS - 1) as f32) / COLUMNS as f32;
    let mut taken: Vec<[bool; COLUMNS]> = Vec::new();
    let (mut cur_r, mut cur_c) = (0usize, 0usize);
    let mut tiles = Vec::with_capacity(n);
    for i in 0..n {
        let (cs, rs) = span(i, n);
        let (r, c) = loop {
            if cur_c + cs > COLUMNS {
                cur_r += 1;
                cur_c = 0;
                continue;
            }
            while taken.len() < cur_r + rs {
                taken.push([false; COLUMNS]);
            }
            let free = (cur_r..cur_r + rs).all(|r| taken[r][cur_c..cur_c + cs].iter().all(|t| !t));
            if free {
                break (cur_r, cur_c);
            }
            cur_c += 1;
        };
        for line in &mut taken[r..r + rs] {
            line[c..c + cs].fill(true);
        }
        cur_c = c + cs;
        tiles.push(Tile {
            x: c as f32 * (col + GAP),
            y: r as f32 * (row + GAP),
            width: cs as f32 * col + (cs - 1) as f32 * GAP,
            height: rs as f32 * row + (rs - 1) as f32 * GAP,
        });
    }
    let rows = taken.len();
    let height = rows as f32 * row + rows.saturating_sub(1) as f32 * GAP;
    Mosaic {
        tiles,
        width,
        height,
        cover: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(m: &Mosaic) -> Vec<Vec<(i32, i32)>> {
        // Tiles grouped by top edge, as (x, width) rounded.
        let mut out: Vec<(i32, Vec<(i32, i32)>)> = Vec::new();
        for t in &m.tiles {
            let y = t.y.round() as i32;
            let cell = (t.x.round() as i32, t.width.round() as i32);
            match out.iter_mut().find(|(ty, _)| *ty == y) {
                Some((_, v)) => v.push(cell),
                None => out.push((y, vec![cell])),
            }
        }
        out.into_iter().map(|(_, v)| v).collect()
    }

    #[test]
    fn a_video_box_has_the_clips_shape_within_400_by_300() {
        assert_eq!(video_box(None), (400., 225.));
        assert_eq!(video_box(Some((0, 0))), (400., 225.));
        assert_eq!(video_box(Some((1600, 900))), (400., 225.));
        assert_eq!(video_box(Some((900, 1600))), (169., 300.));
        assert_eq!(video_box(Some((64, 64))), (120., 120.));
        assert_eq!(video_box(Some((100, 1000))), (120., 300.));
    }

    #[test]
    fn one_picture_fits_420_by_320_keeping_its_shape() {
        let wide = &layout(&[Some((2000, 1000))], 600.0)[0];
        assert_eq!((wide.width, wide.height), (420.0, 210.0));
        let tall = &layout(&[Some((1000, 2000))], 600.0)[0];
        assert_eq!((tall.width, tall.height), (160.0, 320.0));
        let small = &layout(&[Some((50, 40))], 600.0)[0];
        assert_eq!((small.width, small.height), (50.0, 40.0), "never enlarged");
        let narrow = &layout(&[Some((2000, 1000))], 300.0)[0];
        assert_eq!((narrow.width, narrow.height), (300.0, 150.0));
        let unknown = &layout(&[None], 600.0)[0];
        assert_eq!((unknown.width, unknown.height), (320.0, 240.0));
        assert!(!unknown.cover);
    }

    #[test]
    fn the_mosaic_follows_the_current_clients_grid() {
        let m = |n: usize| layout(&vec![None; n], 420.0).remove(0);
        // Six columns of 66.7 px with 4 px gaps: halves 208, thirds 137.
        assert_eq!(rows(&m(2)), [vec![(0, 208), (212, 208)]]);
        assert_eq!(m(2).height, 200.0);
        let three = m(3);
        assert_eq!(three.tiles[0].height, 284.0, "one tall");
        assert_eq!(rows(&three), [vec![(0, 208), (212, 208)], vec![(212, 208)]]);
        assert_eq!(rows(&m(4)), vec![vec![(0, 208), (212, 208)]; 2]);
        let thirds = vec![(0, 137), (141, 137), (283, 137)];
        assert_eq!(
            rows(&m(5)),
            [vec![(0, 208), (212, 208)], thirds.clone()],
            "two over three"
        );
        assert_eq!(rows(&m(6)), [thirds.clone(), thirds.clone()]);
        assert_eq!(
            rows(&m(9)),
            [thirds.clone(), thirds.clone(), thirds.clone()]
        );
        let seven = rows(&m(7));
        assert_eq!(seven[0], [(0, 420)], "first full width");
        assert_eq!(&seven[1..], [thirds.clone(), thirds.clone()]);
        let ten = rows(&m(10));
        assert_eq!(ten[0], [(0, 420)]);
        assert_eq!(&ten[1..], [thirds.clone(), thirds.clone(), thirds]);
        assert_eq!(m(10).height, 4.0 * 140.0 + 3.0 * GAP);
        assert!(m(10).cover);
    }

    #[test]
    fn more_than_ten_start_another_block() {
        let blocks = layout(&[None; 12], 420.0);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].tiles.len(), 10);
        assert_eq!(blocks[1].tiles.len(), 2);
        assert!(layout(&[], 420.0).is_empty());
    }

    #[test]
    fn pictures_are_told_apart_by_type_then_name() {
        let a = |mime: Option<&str>, name: &str| {
            serde_json::from_value::<Attachment>(serde_json::json!({
                "id": "a", "filename": name, "size": 1, "mime": mime
            }))
            .unwrap()
        };
        assert!(is_picture(&a(Some("image/png"), "x.bin")));
        assert!(is_picture(&a(Some("IMAGE/JPEG"), "x")));
        assert!(is_picture(&a(None, "cat.WEBP")));
        assert!(!is_picture(&a(Some("image/svg+xml"), "x.svg")));
        assert!(!is_picture(&a(Some("application/pdf"), "x.png")));
        assert!(!is_picture(&a(None, "notes.txt")));
    }

    #[test]
    fn big_pictures_come_as_the_servers_preview() {
        let a = |mime: &str, size: Option<(u32, u32)>| Attachment {
            id: "a".into(),
            filename: "x".into(),
            size: 1,
            mime_type: Some(mime.into()),
            url: None,
            width: size.map(|s| s.0),
            height: size.map(|s| s.1),
            duration_ms: None,
            waveform: None,
        };
        let row = (420, 320);
        let big = Some((4032, 3024));
        assert!(takes_preview(&a("image/jpeg", big), true, row));
        assert!(
            takes_preview(&a("image/webp", None), true, row),
            "size unknown"
        );
        assert!(
            !takes_preview(&a("image/jpeg", big), false, row),
            "no previews"
        );
        assert!(
            !takes_preview(&a("image/gif", big), true, row),
            "never scaled"
        );
        assert!(!takes_preview(&a("image/png", Some((800, 600))), true, row));
        assert!(
            !takes_preview(&a("image/png", big), true, (1260, 960)),
            "a preview would look soft"
        );
        // A type only the server can show: a picture when it converted it.
        let heic = a("image/heic", big);
        assert!(is_picture(&heic) && takes_preview(&heic, false, (4000, 3000)));
        assert!(!is_picture(&a("image/heic", None)));
    }
}
