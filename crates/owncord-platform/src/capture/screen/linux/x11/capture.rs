//! The pictures of one screen or window on X11: read when the server says
//! that it changed, with the mouse pointer drawn in.

use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::damage::{ConnectionExt as _, Damage, ReportLevel};
use x11rb::protocol::randr::{ConnectionExt as _, NotifyMask};
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xfixes::{ConnectionExt as _, CursorNotifyMask, GetCursorImageReply};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, ImageFormat, MapState,
    Pixmap, Window,
};

use super::super::{Pictures, Shown, noted};
use super::shm::Memory;
use super::{Lost, Server};
use crate::screen::rules::{Hidden, LOOK};
use crate::screen::{ScreenProblem, Size, SourceId};

/// What is shared.
#[derive(Debug, Clone, Copy)]
enum Of {
    Monitor(u32),
    Window(Window),
}

/// Where its pixels are now.
#[derive(Debug, Clone, Copy)]
struct Area {
    /// The window's own picture; the screen is read itself.
    pixmap: Option<Pixmap>,
    /// The part of the picture or screen that is shared.
    x: i16,
    y: i16,
    size: Size,
    /// Where that part is on the whole of all screens.
    at: (i32, i32),
    /// What covers the pointer is not the window: its outermost frame.
    frame: Option<Window>,
}

/// The pixels read last.
enum Bytes {
    Shared(Memory),
    /// From a server that shares no memory.
    Sent(Vec<u8>),
}

pub(in crate::capture::screen::linux) struct Capture {
    server: Server,
    of: Of,
    /// `None` while a window is minimised or hidden.
    area: Option<Area>,
    /// The size or place changed: look again before the next picture.
    moved: bool,
    changed: bool,
    damage: Option<Damage>,
    cursor: bool,
    pointer: (i16, i16),
    bytes: Bytes,
    /// Of the picture read last.
    size: Option<Size>,
    fps: u32,
    hidden: Hidden,
    /// When [`Self::withdrawn`] was asked last.
    looked: Instant,
}

impl Capture {
    pub(in crate::capture::screen::linux) fn start(
        source: SourceId,
        cursor: bool,
        fps: u32,
    ) -> Result<Self, ScreenProblem> {
        let server = Server::open()?;
        let id = |id: u64| u32::try_from(id).map_err(|_| ScreenProblem::Gone);
        let of = match source {
            SourceId::Screen { monitor } => Of::Monitor(id(monitor)?),
            SourceId::Window { window, process } => {
                let window = id(window)?;
                let ours = server.claims(window)? == std::process::id();
                if ours || server.process(window)? != process {
                    return Err(ScreenProblem::Gone);
                }
                Of::Window(window)
            }
            SourceId::Portal { .. } => return Err(ScreenProblem::Unsupported),
        };
        let mut this = Self {
            server,
            of,
            area: None,
            moved: true,
            changed: true,
            damage: None,
            cursor,
            pointer: (0, 0),
            bytes: Bytes::Sent(Vec::new()),
            size: None,
            fps,
            hidden: Hidden::default(),
            looked: Instant::now(),
        };
        this.listen()?;
        Ok(this)
    }

    /// Asks the server to tell what changes.
    fn listen(&mut self) -> Result<(), ScreenProblem> {
        let unknown = noted("X11 extension", ScreenProblem::Unsupported);
        let (x, root) = (&self.server.x, self.server.root);
        x.xfixes_query_version(5, 0)
            .map_err(|e| unknown(e.into()))?
            .reply()
            .map_err(&unknown)?;
        let (watched, visual) = match self.of {
            Of::Monitor(_) => {
                let any = NotifyMask::SCREEN_CHANGE | NotifyMask::CRTC_CHANGE;
                x.randr_select_input(root, any).map_err(Lost::from)?;
                let visual = x.setup().roots.iter().find(|r| r.root == root);
                (root, visual.map_or(0, |r| r.root_visual))
            }
            Of::Window(window) => {
                x.composite_query_version(0, 4)
                    .map_err(|e| unknown(e.into()))?
                    .reply()
                    .map_err(&unknown)?;
                let events = EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE;
                let events = ChangeWindowAttributesAux::new().event_mask(events);
                x.change_window_attributes(window, &events)
                    .map_err(Lost::from)?;
                // The window gets a picture of its own, whole also where
                // others cover it.
                x.composite_redirect_window(window, Redirect::AUTOMATIC)
                    .map_err(Lost::from)?;
                let about = x.get_window_attributes(window).map_err(Lost::from)?;
                (window, about.reply().map_err(Lost::from)?.visual)
            }
        };
        if !self.server.plain(visual) {
            tracing::info!(target: "owncord_platform", "the screen has colours of another kind");
            return Err(ScreenProblem::Unsupported);
        }
        // Without it a picture is read every time.
        let known = x
            .damage_query_version(1, 1)
            .ok()
            .and_then(|v| v.reply().ok());
        if known.is_some() {
            let damage = x
                .generate_id()
                .map_err(noted("X11 id", ScreenProblem::Failed))?;
            let made = x.damage_create(damage, watched, ReportLevel::NON_EMPTY);
            if made.map_err(Lost::from)?.check().is_ok() {
                self.damage = Some(damage);
            }
        }
        let shapes = CursorNotifyMask::DISPLAY_CURSOR;
        x.xfixes_select_cursor_input(root, shapes)
            .map_err(Lost::from)?;
        Ok(())
    }

    /// Takes what the server told.
    fn hear(&mut self) -> Result<(), ScreenProblem> {
        let lost = noted("X11 events", ScreenProblem::Failed);
        while let Some(event) = self.server.x.poll_for_event().map_err(&lost)? {
            match event {
                Event::DamageNotify(_) => self.changed = true,
                Event::XfixesCursorNotify(_) => self.changed |= self.cursor,
                Event::DestroyNotify(e) if matches!(self.of, Of::Window(w) if w == e.window) => {
                    return Err(ScreenProblem::Gone);
                }
                Event::ConfigureNotify(_)
                | Event::MapNotify(_)
                | Event::UnmapNotify(_)
                | Event::ReparentNotify(_)
                | Event::RandrNotify(_)
                | Event::RandrScreenChangeNotify(_) => {
                    self.moved = true;
                    self.changed = true;
                }
                // Its shadow: told after the new size.
                Event::PropertyNotify(e) if e.atom == self.server.atoms._GTK_FRAME_EXTENTS => {
                    self.moved = true;
                    self.changed = true;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Where the pixels are now.
    fn look(&self) -> Result<Option<Area>, ScreenProblem> {
        match self.of {
            Of::Monitor(name) => {
                let monitors = self.server.monitors()?;
                let monitor = monitors.iter().find(|m| m.name == name);
                let m = monitor.ok_or(ScreenProblem::Gone)?;
                Ok(Some(Area {
                    pixmap: None,
                    x: m.x,
                    y: m.y,
                    size: Size {
                        width: m.width.into(),
                        height: m.height.into(),
                    },
                    at: (m.x.into(), m.y.into()),
                    frame: None,
                }))
            }
            Of::Window(window) => Ok(self.look_at(window)?),
        }
    }

    /// Whether the window is hidden, and the desktop has it no more. One that
    /// is minimised or on another desktop stays in its list.
    fn withdrawn(&self) -> Result<bool, Lost> {
        let (Of::Window(window), None) = (self.of, self.area) else {
            return Ok(false);
        };
        let list = self.server.atoms._NET_CLIENT_LIST_STACKING;
        let windows = (self.server).numbers(self.server.root, list, AtomEnum::WINDOW)?;
        Ok(!windows.contains(&window))
    }

    fn look_at(&self, window: Window) -> Result<Option<Area>, Lost> {
        let (x, root) = (&self.server.x, self.server.root);
        let shown = x.get_window_attributes(window)?.reply()?.map_state;
        if shown != MapState::VIEWABLE {
            return Ok(None);
        }
        let geometry = x.get_geometry(window)?.reply()?;
        let place = x.translate_coordinates(window, root, 0, 0)?.reply()?;
        let mut frame = window;
        loop {
            let above = x.query_tree(frame)?.reply()?.parent;
            if above == root || above == x11rb::NONE {
                break;
            }
            frame = above;
        }
        // Some apps draw a shadow around their window, as a part of it.
        let shadow = self.server.atoms._GTK_FRAME_EXTENTS;
        let shadow = self.server.numbers(window, shadow, AtomEnum::CARDINAL)?;
        let whole = (geometry.width, geometry.height);
        let (left, top, size) = inside(whole, &shadow);
        let pixmap = x.generate_id().map_err(|_| Lost::Server)?;
        if x.composite_name_window_pixmap(window, pixmap)?
            .check()
            .is_err()
        {
            return Ok(None); // It was hidden just now.
        }
        let border = geometry.border_width;
        let near = |v: u16| i16::try_from(v).unwrap_or(0);
        Ok(Some(Area {
            pixmap: Some(pixmap),
            x: near(border.saturating_add(left)),
            y: near(border.saturating_add(top)),
            size,
            at: (
                i32::from(place.dst_x) + i32::from(left),
                i32::from(place.dst_y) + i32::from(top),
            ),
            frame: Some(frame),
        }))
    }

    /// Reads the pixels of `area`; `false` when the server has none.
    fn read(&mut self, area: &Area) -> Result<bool, ScreenProblem> {
        let x = &self.server.x;
        let from = area.pixmap.unwrap_or(self.server.root);
        let side = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
        let (width, height) = (side(area.size.width), side(area.size.height));
        let length = usize::from(width) * usize::from(height) * 4;
        if !matches!(&self.bytes, Bytes::Shared(m) if m.length() == length) {
            let memory = Memory::new(x, length);
            let bytes = memory.map_or(Bytes::Sent(Vec::new()), Bytes::Shared);
            if let Bytes::Shared(old) = std::mem::replace(&mut self.bytes, bytes) {
                old.forget(x);
            }
        }
        let done = match &mut self.bytes {
            Bytes::Shared(memory) => {
                let format = ImageFormat::Z_PIXMAP.into();
                x.shm_get_image(
                    from,
                    area.x,
                    area.y,
                    width,
                    height,
                    u32::MAX,
                    format,
                    memory.segment,
                    0,
                )
                .map_err(Lost::from)?
                .reply()
                .map(|image| image.size as usize == length)
            }
            bytes => {
                let image = x
                    .get_image(
                        ImageFormat::Z_PIXMAP,
                        from,
                        area.x,
                        area.y,
                        width,
                        height,
                        u32::MAX,
                    )
                    .map_err(Lost::from)?
                    .reply();
                image.map(|image| {
                    let whole = image.data.len() == length;
                    *bytes = Bytes::Sent(image.data);
                    whole
                })
            }
        };
        match done.map_err(Lost::from) {
            Ok(whole) => Ok(whole),
            Err(Lost::Gone) => Ok(false),
            Err(Lost::Server) => Err(ScreenProblem::Failed),
        }
    }

    /// Draws the pointer when it is over `area` and nothing covers that.
    fn draw_pointer(&mut self, area: &Area) -> Option<()> {
        let x = &self.server.x;
        if let Some(frame) = area.frame {
            let under = x.query_pointer(self.server.root).ok()?.reply().ok()?.child;
            if under != frame {
                return None;
            }
        }
        let image = x.xfixes_get_cursor_image().ok()?.reply().ok()?;
        let bytes = match &mut self.bytes {
            Bytes::Shared(memory) => memory.bytes_mut(),
            Bytes::Sent(bytes) => bytes,
        };
        blend(bytes, area.size, &image, area.at);
        Some(())
    }
}

impl Pictures for Capture {
    fn changed(&mut self) -> Result<bool, ScreenProblem> {
        self.hear()?;
        let now = Instant::now();
        if now.duration_since(self.looked) >= LOOK {
            self.looked = now;
            let hidden = self.withdrawn()?;
            if self.hidden.gone(hidden, now) {
                return Err(ScreenProblem::Gone);
            }
        }
        if self.cursor {
            let x = &self.server.x;
            let asked = x.query_pointer(self.server.root).map_err(Lost::from)?;
            let now = asked.reply().map_err(Lost::from)?;
            let now = (now.root_x, now.root_y);
            let before = std::mem::replace(&mut self.pointer, now);
            let over = |at| self.area.is_some_and(|a| near(&a, at));
            self.changed |= now != before && (over(now) || over(before));
        }
        Ok(self.changed || self.damage.is_none())
    }

    fn take(&mut self) -> Result<bool, ScreenProblem> {
        self.changed = false;
        if std::mem::take(&mut self.moved) {
            let area = self.look()?;
            let old = std::mem::replace(&mut self.area, area);
            if let Some(pixmap) = old.and_then(|a| a.pixmap) {
                self.server.x.free_pixmap(pixmap).map_err(Lost::from)?;
            }
        }
        let Some(area) = self.area else {
            return Ok(false);
        };
        if let Some(damage) = self.damage {
            // Before the picture: what changes meanwhile is told again.
            let x = &self.server.x;
            x.damage_subtract(damage, x11rb::NONE, x11rb::NONE)
                .map_err(Lost::from)?;
        }
        if !self.read(&area)? {
            // Its size changed just now, which the server is about to tell.
            self.size = None;
            return Ok(false);
        }
        self.size = Some(area.size);
        if self.cursor {
            self.draw_pointer(&area);
        }
        Ok(true)
    }

    fn shown(&self) -> Option<Shown<'_>> {
        let size = self.size?;
        let bgra = match &self.bytes {
            Bytes::Shared(memory) => memory.bytes(),
            Bytes::Sent(bytes) => bytes,
        };
        Some(Shown {
            bgra,
            stride: size.width as usize * 4,
            size,
        })
    }

    fn set_fps(&mut self, fps: u32) -> Result<(), ScreenProblem> {
        self.fps = fps;
        Ok(())
    }

    fn set_cursor(&mut self, on: bool) {
        self.cursor = on;
        self.changed = true;
    }

    /// The server does not ring, so it is asked a few times for each picture.
    fn patience(&self) -> Duration {
        Duration::from_secs(1) / self.fps.clamp(1, 120) / 3
    }

    fn from(&self) -> &'static str {
        "X11"
    }
}

/// The part of a window of `whole` inside its shadow of left, right, top and
/// bottom.
fn inside(whole: (u16, u16), shadow: &[u32]) -> (u16, u16, Size) {
    let side = |at: usize| (shadow.get(at)).map_or(0, |v| u16::try_from(*v).unwrap_or(0));
    let (left, right, top, bottom) = (side(0), side(1), side(2), side(3));
    let less = |all: u16, a: u16, b: u16| all.checked_sub(a)?.checked_sub(b).filter(|v| *v > 1);
    let (left, top, width, height) = match (less(whole.0, left, right), less(whole.1, top, bottom))
    {
        (Some(width), Some(height)) => (left, top, width, height),
        _ => (0, 0, whole.0, whole.1),
    };
    let size = Size {
        width: width.into(),
        height: height.into(),
    };
    (left, top, size)
}

/// Whether a pointer at `at` may show in `area`: it reaches over the edge.
fn near(area: &Area, at: (i16, i16)) -> bool {
    const REACH: i64 = 64;
    let side = |at: i16, start: i32, length: u32| {
        let from = i64::from(at) - i64::from(start);
        (-REACH..i64::from(length) + REACH).contains(&from)
    };
    side(at.0, area.at.0, area.size.width) && side(at.1, area.at.1, area.size.height)
}

/// Draws `cursor` on the picture `bgra` of `size`, which begins at `at`.
fn blend(bgra: &mut [u8], size: Size, cursor: &GetCursorImageReply, at: (i32, i32)) {
    let left = i32::from(cursor.x) - i32::from(cursor.xhot) - at.0;
    let top = i32::from(cursor.y) - i32::from(cursor.yhot) - at.1;
    let rows = cursor.cursor_image.chunks(usize::from(cursor.width).max(1));
    for (y, row) in (top..).zip(rows) {
        for (x, pixel) in (left..).zip(row) {
            let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
                continue;
            };
            let [blue, green, red, solid] = pixel.to_le_bytes();
            if x >= size.width || y >= size.height || solid == 0 {
                continue;
            }
            let start = (y as usize * size.width as usize + x as usize) * 4;
            let Some(under) = bgra.get_mut(start..start + 3) else {
                continue;
            };
            for (under, over) in under.iter_mut().zip([blue, green, red]) {
                // The pointer's colours are already times how solid it is.
                let left = u16::from(*under) * u16::from(u8::MAX - solid) / u16::from(u8::MAX);
                *under = u8::try_from(left + u16::from(over)).unwrap_or(u8::MAX);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size {
        width: 3,
        height: 2,
    };

    #[test]
    fn the_pointer_is_drawn_where_it_points_and_cut_at_the_edge() {
        let cursor = GetCursorImageReply {
            x: 102,
            y: 51,
            width: 2,
            height: 2,
            xhot: 1,
            yhot: 0,
            // Clear, half red, white, white.
            cursor_image: vec![0, 0x8080_0000, 0xffff_ffff, 0xffff_ffff],
            ..GetCursorImageReply::default()
        };
        let mut picture = [100_u8, 100, 100, 0].repeat(6);
        blend(&mut picture, SIZE, &cursor, (100, 50));
        let pixel = |x: usize, y: usize| &picture[(y * 3 + x) * 4..][..3];
        assert_eq!(pixel(1, 1), [100, 100, 100], "clear");
        assert_eq!(pixel(2, 1), [49, 49, 177]);
        assert_eq!(pixel(2, 0), [100, 100, 100]);
        // Half outside at the left.
        blend(&mut picture, SIZE, &cursor, (102, 51));
        assert_eq!(&picture[..3], [49, 49, 177]);
        assert_eq!(&picture[12..15], [255, 255, 255]);
    }

    #[test]
    fn a_window_is_shared_without_its_shadow() {
        let size = |width, height| Size { width, height };
        assert_eq!(inside((100, 80), &[]), (0, 0, size(100, 80)));
        let shadow = [10, 12, 8, 14];
        assert_eq!(inside((100, 80), &shadow), (10, 8, size(78, 58)));
        // Nonsense is left alone.
        assert_eq!(inside((20, 80), &shadow), (0, 0, size(20, 80)));
        assert_eq!(inside((100, 80), &[u32::MAX; 4]), (0, 0, size(100, 80)));
    }
}
