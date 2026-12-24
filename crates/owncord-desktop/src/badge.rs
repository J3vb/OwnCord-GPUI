//! The unread badge (design note `docs/architecture/platform.md`
//! section 4): what the taskbar and the tray show for the unread count.
//!
//! - Windows: an overlay icon on the taskbar button, the count up to 9 and
//!   "9+" above, and the tray icon with a red dot while the count is above
//!   0;
//! - Linux: the launcher count (Unity `LauncherEntry`, read by KDE Plasma
//!   and Ubuntu's dock) and the tray icon with a red dot and the "9+" label
//!   beside it (the AppIndicator label), which is all stock GNOME shows.
//!
//! Copied in part from J3vb/OwnCord `Client/src-tauri/src/unread_badge.rs`
//! (AGPL-3.0): the label rule, the overlay drawing and the red dot.

use std::fmt;

use owncord_platform::taskbar::NativeWindow;
use owncord_platform::tray::TrayIcon;

/// Overlay icon edge, px. Windows scales it to the small-icon size.
pub const OVERLAY_SIZE: u32 = 32;

/// The mention badge red (the current client's `--danger-fill`).
const BADGE_RED: [u8; 3] = [0xd0, 0x30, 0x2f];

/// Tray dot radius as a share of the icon's shorter edge.
const DOT_RADIUS: f32 = 0.24;

/// What the badge shows for `count`: nothing at 0, the digit up to 9, "9+"
/// above.
pub fn badge_label(count: u32) -> Option<String> {
    match count {
        0 => None,
        1..=9 => Some(count.to_string()),
        _ => Some("9+".to_owned()),
    }
}

/// A 3x5 pixel glyph, one row per entry, bit 2 the leftmost column.
fn glyph(c: char) -> [u8; 5] {
    match c {
        '0' => [7, 5, 5, 5, 7],
        '1' => [2, 6, 2, 2, 7],
        '2' => [7, 1, 7, 4, 7],
        '3' => [7, 1, 7, 1, 7],
        '4' => [5, 5, 7, 1, 1],
        '5' => [7, 4, 7, 1, 7],
        '6' => [7, 4, 7, 5, 7],
        '7' => [7, 1, 1, 1, 1],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 7],
        '+' => [0, 2, 7, 2, 0],
        _ => [0; 5],
    }
}

/// The taskbar overlay for `count`: a red disc with the label in white;
/// `None` at 0. Drawn here rather than shipped as images.
pub fn overlay_icon(count: u32) -> Option<TrayIcon> {
    let label = badge_label(count)?;
    let size = OVERLAY_SIZE;
    let mut px = vec![0u8; (size * size * 4) as usize];
    let centre = size as f32 / 2.0;
    let (pixels, _) = px.as_chunks_mut::<4>();
    for (at, pixel) in (0..).zip(pixels.iter_mut()) {
        let dx = (at % size) as f32 + 0.5 - centre;
        let dy = (at / size) as f32 + 0.5 - centre;
        // One pixel of edge coverage keeps the disc from looking jagged.
        let alpha = (centre - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
        let [r, g, b] = BADGE_RED;
        *pixel = [r, g, b, (alpha * 255.0) as u8];
    }
    let mut white = |x, y| {
        if let Some(pixel) = pixels.get_mut((y * size + x) as usize) {
            *pixel = [255; 4];
        }
    };
    let chars = label.chars().count() as u32;
    let scale = if chars > 1 { 3 } else { 4 };
    let width = (chars * 4 - 1) * scale;
    let (left, top) = ((size - width) / 2, (size - 5 * scale) / 2);
    for (k, c) in label.chars().enumerate() {
        for (row, bits) in glyph(c).into_iter().enumerate() {
            for col in 0..3u32 {
                if (bits >> (2 - col)) & 1 == 0 {
                    continue;
                }
                let x0 = left + (k as u32 * 4 + col) * scale;
                let y0 = top + row as u32 * scale;
                for y in y0..y0 + scale {
                    for x in x0..x0 + scale {
                        white(x, y);
                    }
                }
            }
        }
    }
    Some(TrayIcon {
        width: size,
        height: size,
        rgba: px,
    })
}

/// `icon` with a red dot in the top-right corner, edges blended over what
/// was there. A malformed icon comes back unchanged.
pub fn with_red_dot(icon: &TrayIcon) -> TrayIcon {
    let (width, height) = (icon.width, icon.height);
    let mut px = icon.rgba.clone();
    if px.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return icon.clone();
    }
    let r = width.min(height) as f32 * DOT_RADIUS;
    let (cx, cy) = (width as f32 - r, r);
    for (at, [red, green, blue, alpha]) in (0..).zip(px.as_chunks_mut::<4>().0) {
        let dx = (at % width) as f32 + 0.5 - cx;
        let dy = (at / width) as f32 + 0.5 - cy;
        let cover = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
        if cover == 0.0 {
            continue;
        }
        let under = f32::from(*alpha) / 255.0;
        let out = cover + under * (1.0 - cover);
        for (colour, badge) in [red, green, blue].into_iter().zip(BADGE_RED) {
            let c = f32::from(badge) * cover + f32::from(*colour) * under * (1.0 - cover);
            *colour = (c / out) as u8;
        }
        *alpha = (out * 255.0) as u8;
    }
    TrayIcon {
        width,
        height,
        rgba: px,
    }
}

/// How a badge change runs: at once on the calling thread (Windows: the
/// overlay belongs to the window's thread), or later on the runtime
/// (Linux: D-Bus).
pub enum BadgeUpdate {
    /// Done, or nothing to do on this OS.
    Done,
    /// Run this on the tokio runtime; it logs a failure and never panics.
    #[cfg(target_os = "linux")]
    Later(std::pin::Pin<Box<dyn Future<Output = ()> + Send>>),
}

impl fmt::Debug for BadgeUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Done => f.write_str("Done"),
            #[cfg(target_os = "linux")]
            Self::Later(_) => f.write_str("Later"),
        }
    }
}

/// The taskbar badge. The tray's dot and label are the tray's
/// ([`crate::TrayModel`]); this draws the taskbar part.
#[derive(Debug)]
pub struct TaskbarBadge {
    #[cfg(target_os = "linux")]
    launcher: owncord_platform::taskbar::LauncherCount,
}

impl TaskbarBadge {
    /// For the app `app_id` (its `.desktop` name on Linux).
    pub fn new(app_id: &str) -> Self {
        #[cfg(not(target_os = "linux"))]
        let _ = app_id;
        Self {
            #[cfg(target_os = "linux")]
            launcher: owncord_platform::taskbar::LauncherCount::new(app_id),
        }
    }

    /// Whether the taskbar shows `a` and `b` in another way: Windows draws
    /// "9+" for all the large counts, and drawing it waits for Explorer.
    pub fn differs(a: u32, b: u32) -> bool {
        if cfg!(windows) {
            badge_label(a) != badge_label(b)
        } else {
            a != b
        }
    }

    /// Shows `count` on the taskbar. `window` is the main window (Windows
    /// draws on its button; with none there is nothing to draw on), and
    /// `description` the overlay's text for assistive tools. Call on the UI
    /// thread. A failure is logged, not raised: the badge is a convenience.
    pub fn show(&self, count: u32, window: Option<NativeWindow>, description: &str) -> BadgeUpdate {
        #[cfg(windows)]
        {
            if let Some(window) = window {
                let icon = overlay_icon(count);
                if let Err(e) =
                    owncord_platform::taskbar::set_overlay(window, icon.as_ref(), description)
                {
                    tracing::debug!(error = %e, "the taskbar refused the badge");
                }
            }
            BadgeUpdate::Done
        }
        #[cfg(target_os = "linux")]
        {
            let _ = (window, description);
            let send = self.launcher.set_later(count);
            BadgeUpdate::Later(Box::pin(async move {
                let _ = send.await;
            }))
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = (count, window, description);
            BadgeUpdate::Done
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_clears_at_zero_and_stops_at_nine_plus() {
        assert_eq!(badge_label(0), None);
        assert_eq!(badge_label(5).as_deref(), Some("5"));
        assert_eq!(badge_label(9).as_deref(), Some("9"));
        assert_eq!(badge_label(12).as_deref(), Some("9+"));
        assert!(overlay_icon(0).is_none());
    }

    #[test]
    fn the_overlay_is_a_red_disc_with_a_white_label() {
        let icon = overlay_icon(12).unwrap();
        let at = |x: u32, y: u32| {
            let i = ((y * OVERLAY_SIZE + x) * 4) as usize;
            [
                icon.rgba[i],
                icon.rgba[i + 1],
                icon.rgba[i + 2],
                icon.rgba[i + 3],
            ]
        };
        assert_eq!(icon.rgba.len(), (OVERLAY_SIZE * OVERLAY_SIZE * 4) as usize);
        assert_eq!(at(0, 0)[3], 0, "the corner is outside the disc");
        assert_eq!(at(16, 2), [0xd0, 0x30, 0x2f, 255], "the disc is badge red");
        // "9+" at scale 3 starts at x=5, y=8: the 9's top-left pixel is set.
        assert_eq!(at(5, 8), [255, 255, 255, 255]);
    }

    #[test]
    fn the_dot_sits_top_right_and_leaves_the_rest() {
        let icon = TrayIcon {
            width: 32,
            height: 32,
            rgba: [10, 20, 30, 255].repeat(32 * 32),
        };
        let dotted = with_red_dot(&icon);
        let at = |x: u32, y: u32| {
            let i = ((y * 32 + x) * 4) as usize;
            &dotted.rgba[i..i + 4]
        };
        assert_eq!(at(26, 5), [0xd0, 0x30, 0x2f, 255], "inside the dot");
        assert_eq!(at(2, 30), [10, 20, 30, 255], "outside the dot");
        let short = TrayIcon {
            rgba: vec![0; 3],
            ..icon
        };
        assert_eq!(with_red_dot(&short), short, "malformed: unchanged");
    }
}
