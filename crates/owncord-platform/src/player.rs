//! YouTube's own player in the system's web view (D-455): one page of ours
//! that holds the player and nothing else. Windows only; Linux has no web
//! view we ship.
//!
//! The web view keeps nothing between two players, loads no page but ours,
//! and can neither ask for a permission, save a file nor open a window.

use std::path::Path;

use tokio::sync::mpsc;

use crate::taskbar::NativeWindow;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::Player;

/// Why no player opened.
#[derive(Debug, thiserror::Error)]
pub enum PlayerError {
    /// This system has no web view for it.
    #[error("no web view on this system")]
    Unavailable,
    /// Not the id of a YouTube video.
    #[error("not a video id")]
    BadVideo,
    /// The web view refused something.
    #[error("the web view failed: {0}")]
    Failed(String),
}

/// What an open player reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerEvent {
    /// The user followed a link to YouTube in it, for their browser.
    Link(String),
    /// The user turned its full screen on or off. The web view only fills its
    /// own area; the window has to follow.
    FullScreen(bool),
    /// Its process ended, and the player shows nothing any more.
    Gone,
}

/// The events of one player, until it is dropped.
pub type PlayerEvents = mpsc::Receiver<PlayerEvent>;

/// The web view of a system without one.
#[cfg(not(windows))]
#[derive(Debug)]
pub enum Player {}

/// Whether [`open`] can work here: the system's web view is installed.
#[must_use]
pub fn available() -> bool {
    #[cfg(windows)]
    return windows::available();
    #[cfg(not(windows))]
    false
}

/// Opens a player for `video` and starts it. It draws nothing until its view
/// is attached to `window`. `data` is a directory of ours for the web view's
/// own files. Call on the thread of `window`, outside its event handlers.
///
/// # Errors
///
/// When there is no web view, or it refuses to start.
pub async fn open(
    window: NativeWindow,
    data: &Path,
    video: &str,
) -> Result<(Player, PlayerEvents), PlayerError> {
    let page = page(video).ok_or(PlayerError::BadVideo)?;
    #[cfg(windows)]
    return windows::open(window, data, page).await;
    #[cfg(not(windows))]
    {
        let _ = (window, data, page);
        Err(PlayerError::Unavailable)
    }
}

/// Our page around the player of `video`.
fn page(video: &str) -> Option<String> {
    let id = video.len() == 11
        && video
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    id.then(|| include_str!("player/page.html").replace("{video}", video))
}

/// Whether a link followed in the player may go to the user's browser.
#[cfg_attr(
    not(any(windows, test)),
    expect(dead_code, reason = "only Windows has a player")
)]
fn leads_to_youtube(link: &str) -> bool {
    let Some(rest) = link.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    matches!(
        host,
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "youtu.be"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_holds_the_player_of_the_video() {
        let page = page("dQw4w9WgXcQ").unwrap_or_default();
        assert!(page.contains("https://www.youtube.com/embed/dQw4w9WgXcQ?autoplay=1"));
    }

    #[test]
    fn only_a_video_id_goes_into_the_page() {
        for video in ["", "short", "dQw4w9WgXc\"", "dQw4w9WgXcQQ", "aaaaa/aaaaa"] {
            assert_eq!(page(video), None, "{video}");
        }
    }

    #[test]
    fn only_youtube_links_go_to_the_browser() {
        assert!(leads_to_youtube(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        ));
        assert!(leads_to_youtube("https://youtu.be/dQw4w9WgXcQ"));
        for link in [
            "http://www.youtube.com/",
            "https://www.youtube.com.example.org/",
            "https://www.youtube.com@example.org/",
            "https://example.org/https://www.youtube.com/",
            "file:///c:/windows",
        ] {
            assert!(!leads_to_youtube(link), "{link}");
        }
    }
}
