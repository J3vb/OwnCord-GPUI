//! The icons on the pictures of a video, as large and as full as the ones
//! the current client gets from its web view: play, pause, sound and full
//! screen, on a square of 24.

use gpui::{IntoElement, Pixels, Styled as _, svg, white};

/// An icon of a video's controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerIcon {
    /// It plays when pressed.
    Play,
    /// It pauses when pressed.
    Pause,
    /// The sound is on.
    Sound,
    /// The sound is off.
    Silent,
    /// Fills the screen.
    Fill,
    /// Leaves the full screen.
    Shrink,
}

macro_rules! drawing {
    ($($body:literal),+) => {
        concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" "##,
            r##"fill="#000" stroke="#000" stroke-width="0">"##,
            $($body,)+
            "</svg>"
        )
    };
}

impl PlayerIcon {
    fn drawing(self) -> &'static str {
        match self {
            Self::Play => drawing!(r#"<path d="M8 5v14l11-7z"/>"#),
            Self::Pause => {
                drawing!(r#"<path d="M6 5h4v14H6zM14 5h4v14h-4z"/>"#)
            }
            Self::Sound => drawing!(
                r#"<path d="M3 9v6h4l5 5V4L7 9z"/>"#,
                r#"<path d="M14 8a4.5 4.5 0 0 1 0 8z"/>"#,
                r#"<path d="M14 4.2a8 8 0 0 1 0 15.6" fill="none" stroke-width="2"/>"#
            ),
            Self::Silent => drawing!(
                r#"<path d="M3 9v6h4l5 5V4L7 9z"/>"#,
                r#"<path d="M15 9.5l5 5M20 9.5l-5 5" fill="none" stroke-width="2"/>"#
            ),
            Self::Fill => drawing!(
                r#"<path d="M10 6H6v4M14 6h4v4M6 14v4h4M18 14v4h-4" "#,
                r#"fill="none" stroke-width="2"/>"#
            ),
            Self::Shrink => drawing!(
                r#"<path d="M9 5v4H5M15 5v4h4M5 15h4v4M19 15h-4v4" "#,
                r#"fill="none" stroke-width="2"/>"#
            ),
        }
    }
}

/// `icon` on a square of `size`, white in every theme.
pub fn player_icon(icon: PlayerIcon, size: Pixels) -> impl IntoElement {
    svg()
        .data(icon.drawing().as_bytes())
        .size(size)
        .flex_none()
        .text_color(white())
}
