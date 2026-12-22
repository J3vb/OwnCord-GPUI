//! A server's icon: its picture, or the first letter of its name on its
//! colour until there is one.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, FontWeight, Global, IntoElement, ObjectFit, ParentElement as _, Pixels, RenderImage,
    RenderOnce, SharedString, Styled as _, StyledImage as _, Window, div, img,
};

use crate::theme::{Theme, avatar_color, avatar_initial};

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
                .bg(avatar_color(&self.name))
                .flex()
                .items_center()
                .justify_center()
                .text_size(self.size * 0.5)
                .font_weight(FontWeight::BOLD)
                .text_color(t.colors.on_fill)
                .child(avatar_initial(&self.name)),
        }
    }
}
