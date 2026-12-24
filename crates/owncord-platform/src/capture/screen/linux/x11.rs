//! X11: the screens and windows, and the pictures of one (`x11/capture.rs`).
//!
//! GStreamer's `ximagesrc` is not used: it ends the whole app when a shared
//! window closes (G-656, D-294).

use x11rb::connection::Connection as _;
use x11rb::protocol::randr::{ConnectionExt as _, ModeFlag, ModeInfo, MonitorInfo};
use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, MapState, Visualid, Window};
use x11rb::rust_connection::{ConnectionError, ReplyError, RustConnection};

use super::noted;
use crate::screen::listing::{Facts, shareable};
use crate::screen::rules::meet;
use crate::screen::{ScreenProblem, Size, Source, SourceId};

mod capture;
mod shm;

pub(super) use capture::Capture;

x11rb::atom_manager! {
    /// What window managers say about windows.
    Atoms: AtomsCookie {
        _NET_CLIENT_LIST_STACKING,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_STATE,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_WINDOW_TYPE_DOCK,
        _GTK_FRAME_EXTENTS,
        UTF8_STRING,
    }
}

/// The most of a property that is read, in units of four bytes.
const MOST: u32 = 4096;

/// A connection to the X server.
struct Server {
    x: RustConnection,
    root: Window,
    atoms: Atoms,
}

/// Why a question about something had no answer.
enum Lost {
    /// It is not there any more.
    Gone,
    /// The server is not.
    Server,
}

impl From<ReplyError> for Lost {
    fn from(error: ReplyError) -> Self {
        match error {
            ReplyError::X11Error(_) => Self::Gone,
            ReplyError::ConnectionError(_) => Self::Server,
        }
    }
}

impl From<ConnectionError> for Lost {
    fn from(_: ConnectionError) -> Self {
        Self::Server
    }
}

impl From<Lost> for ScreenProblem {
    fn from(lost: Lost) -> Self {
        match lost {
            Lost::Gone => Self::Gone,
            Lost::Server => Self::Failed,
        }
    }
}

impl Server {
    fn open() -> Result<Self, ScreenProblem> {
        let (x, screen) = x11rb::connect(None).map_err(noted("X11", ScreenProblem::Unsupported))?;
        let root = (x.setup().roots.get(screen)).ok_or(ScreenProblem::Unsupported)?;
        let root = root.root;
        let atoms = Atoms::new(&x)
            .map_err(noted("X11 names", ScreenProblem::Failed))?
            .reply()
            .map_err(noted("X11 names", ScreenProblem::Failed))?;
        Ok(Self { x, root, atoms })
    }

    fn monitors(&self) -> Result<Vec<MonitorInfo>, ScreenProblem> {
        let monitors = self
            .x
            .randr_get_monitors(self.root, true)
            .map_err(noted("screens", ScreenProblem::Failed))?
            .reply()
            .map_err(noted("screens", ScreenProblem::Unsupported))?;
        Ok(monitors.monitors)
    }

    /// Pictures a second `monitor` shows: of its fastest output, when it has
    /// several.
    fn refresh(&self, monitor: &MonitorInfo) -> Option<u32> {
        let about = self
            .x
            .randr_get_screen_resources_current(self.root)
            .ok()?
            .reply()
            .ok()?;
        let of = |output: &u32| {
            let output = self
                .x
                .randr_get_output_info(*output, 0)
                .ok()?
                .reply()
                .ok()?;
            let crtc = self.x.randr_get_crtc_info(output.crtc, 0).ok()?;
            let mode = crtc.reply().ok()?.mode;
            about.modes.iter().find(|m| m.id == mode).and_then(rate)
        };
        monitor.outputs.iter().filter_map(of).max()
    }

    /// A property that is a list of numbers; empty without it.
    fn numbers(&self, window: Window, name: Atom, kind: AtomEnum) -> Result<Vec<u32>, Lost> {
        let reply = self
            .x
            .get_property(false, window, name, kind, 0, MOST)?
            .reply()?;
        Ok(reply.value32().map(Iterator::collect).unwrap_or_default())
    }

    fn title(&self, window: Window) -> Result<String, Lost> {
        let named = [
            (self.atoms._NET_WM_NAME, self.atoms.UTF8_STRING),
            (AtomEnum::WM_NAME.into(), AtomEnum::ANY.into()),
        ];
        for (name, kind) in named {
            let reply = self
                .x
                .get_property(false, window, name, kind, 0, MOST)?
                .reply()?;
            if reply.format == 8 && !reply.value.is_empty() {
                return Ok(String::from_utf8_lossy(&reply.value).into_owned());
            }
        }
        Ok(String::new())
    }

    /// The process the window says it belongs to: enough to know our own.
    fn claims(&self, window: Window) -> Result<u32, Lost> {
        let process = self.numbers(window, self.atoms._NET_WM_PID, AtomEnum::CARDINAL)?;
        Ok(process.first().copied().unwrap_or(0))
    }

    /// The process that made the window, as the server knows it; 0 when it
    /// does not. A sandboxed app says a number of its own, which here can be
    /// another app, and that one would be heard with the window.
    fn process(&self, window: Window) -> Result<u32, Lost> {
        let mask = ClientIdMask::LOCAL_CLIENT_PID;
        let of = [ClientIdSpec {
            client: window,
            mask,
        }];
        let known = match self.x.res_query_client_ids(&of) {
            Ok(asked) => asked.reply(),
            Err(ConnectionError::UnsupportedExtension) => return Ok(0),
            Err(error) => return Err(error.into()),
        };
        match known {
            Ok(known) => {
                let pid = known.ids.iter().find(|i| i.spec.mask == mask);
                Ok(pid.and_then(|i| i.value.first().copied()).unwrap_or(0))
            }
            Err(ReplyError::X11Error(_)) => Ok(0),
            Err(error) => Err(error.into()),
        }
    }

    fn facts(&self, window: Window) -> Result<Facts, Lost> {
        let shown = self.x.get_window_attributes(window)?.reply()?.map_state;
        let size = self.x.get_geometry(window)?.reply()?;
        let state = self.numbers(window, self.atoms._NET_WM_STATE, AtomEnum::ATOM)?;
        let kind = self.numbers(window, self.atoms._NET_WM_WINDOW_TYPE, AtomEnum::ATOM)?;
        let owner = AtomEnum::WM_TRANSIENT_FOR.into();
        let owner = self.numbers(window, owner, AtomEnum::WINDOW)?;
        let part = [
            self.atoms._NET_WM_WINDOW_TYPE_DESKTOP,
            self.atoms._NET_WM_WINDOW_TYPE_DOCK,
        ];
        let minimised = state.contains(&self.atoms._NET_WM_STATE_HIDDEN);
        Ok(Facts {
            process: self.claims(window)?,
            title: self.title(window)?,
            class: String::new(),
            visible: (shown == MapState::VIEWABLE || minimised)
                && !kind.iter().any(|k| part.contains(k)),
            cloaked: false,
            tool: state.contains(&self.atoms._NET_WM_STATE_SKIP_TASKBAR),
            app: false,
            owned: owner.first().is_some_and(|o| *o != 0 && *o != self.root),
            width: size.width.into(),
            height: size.height.into(),
            minimised,
        })
    }

    /// The windows that can be shared, from front to back.
    fn windows(&self) -> Result<Vec<Source>, Lost> {
        let list = self.atoms._NET_CLIENT_LIST_STACKING;
        let windows = self.numbers(self.root, list, AtomEnum::WINDOW)?;
        let own = std::process::id();
        let mut found = Vec::new();
        for window in windows.into_iter().rev() {
            let facts = match self.facts(window) {
                Ok(facts) => facts,
                Err(Lost::Gone) => continue,
                Err(Lost::Server) => return Err(Lost::Server),
            };
            if shareable(&facts, own) {
                let process = match self.process(window) {
                    Ok(process) => process,
                    Err(Lost::Gone) => continue,
                    Err(Lost::Server) => return Err(Lost::Server),
                };
                found.push(Source {
                    id: SourceId::Window {
                        window: window.into(),
                        process,
                    },
                    title: facts.title,
                    number: 0,
                    size: Size {
                        width: facts.width,
                        height: facts.height,
                    },
                    refresh: None,
                });
            }
        }
        Ok(found)
    }

    /// Whether a pixel of `visual` is blue, green, red and a spare byte.
    fn plain(&self, visual: Visualid) -> bool {
        let setup = self.x.setup();
        let depths = setup.roots.iter().flat_map(|r| &r.allowed_depths);
        let found = depths
            .flat_map(|d| d.visuals.iter().map(move |v| (d.depth, v)))
            .find(|(_, v)| v.visual_id == visual);
        found.is_some_and(|(depth, v)| {
            let wide =
                (setup.pixmap_formats.iter()).any(|f| f.depth == depth && f.bits_per_pixel == 32);
            wide && setup.image_byte_order == x11rb::protocol::xproto::ImageOrder::LSB_FIRST
                && (v.red_mask, v.green_mask, v.blue_mask) == (0xff_0000, 0xff00, 0xff)
        })
    }
}

/// Pictures a second of a mode, corrected as `xrandr` does.
fn rate(mode: &ModeInfo) -> Option<u32> {
    let has = |flag: ModeFlag| u32::from(mode.mode_flags) & u32::from(flag) != 0;
    let pixels = u64::from(mode.htotal) * u64::from(mode.vtotal);
    let doubled = u64::from(has(ModeFlag::DOUBLE_SCAN)) + 1;
    let clock = u64::from(mode.dot_clock) * (u64::from(has(ModeFlag::INTERLACE)) + 1);
    let pixels = pixels * doubled;
    let rate = (clock + pixels / 2).checked_div(pixels)?;
    u32::try_from(rate).ok().filter(|r| *r > 0)
}

pub(super) fn sources() -> Result<Vec<Source>, ScreenProblem> {
    let server = Server::open()?;
    let screens = (1..).zip(server.monitors()?).map(|(number, m)| Source {
        id: SourceId::Screen {
            monitor: m.name.into(),
        },
        title: String::new(),
        number,
        size: Size {
            width: m.width.into(),
            height: m.height.into(),
        },
        refresh: server.refresh(&m),
    });
    let mut sources: Vec<_> = screens.collect();
    sources.extend(server.windows()?);
    Ok(sources)
}

/// Whether any of `window` is on the screen `monitor`; `None` without either
/// of them.
pub(super) fn window_is_on(window: Window, monitor: u64) -> Option<bool> {
    let server = Server::open().ok()?;
    let monitors = server.monitors().ok()?;
    let screen = monitors.iter().find(|m| u64::from(m.name) == monitor)?;
    let size = server.x.get_geometry(window).ok()?.reply().ok()?;
    let at = server
        .x
        .translate_coordinates(window, server.root, 0, 0)
        .ok()?
        .reply()
        .ok()?;
    let area = |x: i16, y: i16, width: u16, height: u16| {
        let (left, top) = (i32::from(x), i32::from(y));
        [left, top, left + i32::from(width), top + i32::from(height)]
    };
    Some(meet(
        area(at.dst_x, at.dst_y, size.width, size.height),
        area(screen.x, screen.y, screen.width, screen.height),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_s_rate_is_what_the_screen_shows() {
        let mode = |dot_clock, htotal, vtotal, mode_flags| ModeInfo {
            dot_clock,
            htotal,
            vtotal,
            mode_flags,
            ..ModeInfo::default()
        };
        let none = ModeFlag::from(0_u32);
        assert_eq!(rate(&mode(148_500_000, 2200, 1125, none)), Some(60));
        assert_eq!(rate(&mode(346_500_000, 2080, 1157, none)), Some(144));
        let interlaced = mode(74_250_000, 2200, 1125, ModeFlag::INTERLACE);
        assert_eq!(rate(&interlaced), Some(60));
        assert_eq!(rate(&mode(0, 2200, 1125, none)), None);
        assert_eq!(rate(&mode(1, 0, 0, none)), None);
    }
}
