//! A server's icon: its picture, or the initials of its name until there is
//! one.
//!
//! The initials and their colour follow J3vb/OwnCord (AGPL-3.0):
//! `Client/src/lib/prefs/serverRailLayout.ts` (`serverInitials`) and
//! `Client/src/app/connectProfiles.ts`; the tile of the public list
//! `Client/src/features/connection/serverIcon.ts`.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, Div, FontWeight, Global, IntoElement, ObjectFit, ParentElement as _, Pixels, RenderImage,
    RenderOnce, SharedString, Styled as _, StyledImage as _, Window, div, img,
    prelude::FluentBuilder as _,
};

use crate::kit::{IconName, icon};
use crate::theme::{Theme, avatar_initial, folder_color, listed_color};

/// The first letters of the first two words of `name` ("Game Night Crew" is
/// "GN"), or the first two letters of a single word.
#[must_use]
pub fn server_initials(name: &str) -> String {
    let words: Vec<Vec<char>> = (name.split_whitespace())
        .map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect())
        .filter(|w: &Vec<char>| !w.is_empty())
        .collect();
    let letters: String = match words.as_slice() {
        [] => return "?".to_owned(),
        [word] => word.iter().take(2).collect(),
        [first, second, ..] => first.iter().take(1).chain(second.iter().take(1)).collect(),
    };
    letters.to_uppercase()
}

/// Whether a server goes by its bare address, whose digits say little.
fn is_address(name: &str) -> bool {
    let name = name.trim();
    let bare = name.trim_start_matches('[').trim_end_matches(']');
    name.parse::<std::net::SocketAddr>().is_ok() || bare.parse::<std::net::IpAddr>().is_ok()
}

/// One server's picture; no image when what the server sent was none.
struct Picture {
    hash: String,
    image: Option<Arc<RenderImage>>,
}

/// The pictures of the servers, by server key.
#[derive(Default)]
pub struct ServerPictures(HashMap<String, Picture>);

impl Global for ServerPictures {}

impl ServerPictures {
    /// Whether the icon `hash` of the server `key` was set already.
    #[must_use]
    pub fn has(key: &str, hash: &str, cx: &App) -> bool {
        cx.try_global::<Self>()
            .and_then(|p| p.0.get(key))
            .is_some_and(|p| p.hash == hash)
    }

    /// Whether the server `key` has a picture to show.
    #[must_use]
    pub fn shows(key: &str, cx: &App) -> bool {
        cx.try_global::<Self>()
            .and_then(|p| p.0.get(key))
            .is_some_and(|p| p.image.is_some())
    }

    /// Shows `image` for the server `key`; `None` keeps the letter, so the
    /// icon `hash` is not asked for again.
    pub fn set(key: &str, hash: &str, image: Option<Arc<RenderImage>>, cx: &mut App) {
        let picture = Picture {
            hash: hash.to_owned(),
            image,
        };
        let old = cx
            .default_global::<Self>()
            .0
            .insert(key.to_owned(), picture);
        Self::changed(old, cx);
    }

    /// The server `key` has no icon, or is gone.
    pub fn remove(key: &str, cx: &mut App) {
        if let Some(old) = cx.default_global::<Self>().0.remove(key) {
            Self::changed(Some(old), cx);
        }
    }

    fn changed(old: Option<Picture>, cx: &mut App) {
        if let Some(image) = old.and_then(|p| p.image) {
            cx.drop_image(image, None);
        }
        // Rare, and any view may show the server.
        cx.refresh_windows();
    }
}

/// The icon of one server, square with rounded corners.
#[derive(IntoElement)]
pub struct ServerIcon {
    key: SharedString,
    name: SharedString,
    size: Pixels,
    radius: Option<Pixels>,
}

impl ServerIcon {
    /// The icon of the server `key`, called `name`, at `size`.
    pub fn new(key: impl Into<SharedString>, name: impl Into<SharedString>, size: Pixels) -> Self {
        Self {
            key: key.into(),
            name: name.into(),
            size,
            radius: None,
        }
    }

    /// Rounds the corners by `radius` instead of the theme's small radius.
    #[must_use]
    pub fn radius(mut self, radius: Pixels) -> Self {
        self.radius = Some(radius);
        self
    }
}

impl RenderOnce for ServerIcon {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let radius = self.radius.unwrap_or(t.radius.sm);
        let picture = cx
            .try_global::<ServerPictures>()
            .and_then(|p| p.0.get(self.key.as_ref()))
            .and_then(|p| p.image.clone());
        let tile = div().flex_none().size(self.size).rounded(radius);
        match picture {
            Some(image) => tile.child(
                img(image)
                    .size_full()
                    .rounded(radius)
                    .object_fit(ObjectFit::Cover),
            ),
            None => tile
                .bg(folder_color(0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(self.size * 0.5)
                .font_weight(FontWeight::BOLD)
                .text_color(t.colors.on_fill)
                .map(|d| {
                    if is_address(&self.name) {
                        d.child(icon(IconName::Server).size(self.size * 0.62))
                    } else {
                        d.child(server_initials(&self.name))
                    }
                }),
        }
    }
}

/// The tile of a server of the public list: the first letter of its name. The
/// list brings no pictures, and none is asked of a server nobody picked.
#[must_use]
pub fn listed_tile(name: &str, size: Pixels, letter: Pixels, cx: &App) -> Div {
    div()
        .flex_none()
        .size(size)
        .rounded(Theme::of(cx).radius.sm)
        .bg(listed_color(name))
        .flex()
        .items_center()
        .justify_center()
        .text_size(letter)
        .font_weight(FontWeight::BOLD)
        .text_color(gpui::white())
        .child(avatar_initial(name))
}

#[cfg(test)]
mod tests {
    use super::{is_address, server_initials};

    #[test]
    fn a_server_shows_two_initials() {
        for (name, shown) in [
            ("OwnCord Server", "OS"),
            ("Game Night Crew", "GN"),
            ("friends", "FR"),
            ("(x) club", "XC"),
            ("***", "?"),
        ] {
            assert_eq!(server_initials(name), shown, "{name}");
        }
    }

    #[test]
    fn an_address_is_told_from_a_name() {
        for name in ["192.168.1.4", "10.0.0.2:8443", "[::1]:8443", "::1"] {
            assert!(is_address(name), "{name}");
        }
        assert!(!is_address("chat.example:8443"));
    }
}
