//! A person's or a group's picture: a circle with their picture, or with the
//! first letter of their name while there is none.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, EntityId, FontWeight, Hsla, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, Pixels, RenderImage, RenderOnce, SharedString, StatefulInteractiveElement,
    Styled as _, StyledImage as _, Window, div, px,
};
use owncord_client::types::UserStatus;

use crate::components::status_color;
use crate::theme::{Theme, avatar_color, avatar_initial};

/// What an [`Avatar`] draws, asked for when it is drawn. `owncord-services`
/// has the one that loads from a server.
pub trait AvatarImages {
    /// The picture for a circle of `side` physical pixels; `None` while it
    /// loads and when there is none to show. `view` draws it, and is drawn
    /// again when that changes.
    fn image(&self, side: u32, view: EntityId, cx: &mut App) -> Option<Arc<RenderImage>>;

    /// The pointer came onto the row it is in, or left it: a picture that
    /// moves plays meanwhile.
    fn hovered(&self, on: bool, cx: &mut App);

    /// Where it is drawn, by which tests find it on the screen.
    fn place(&self) -> String;
}

/// Someone's picture, to give to an [`Avatar`] and to the row it is in.
#[derive(Clone)]
pub struct AvatarPicture(Rc<dyn AvatarImages>);

impl AvatarPicture {
    /// The picture `images` gives.
    pub fn new(images: impl AvatarImages + 'static) -> Self {
        Self(Rc::new(images))
    }

    /// The pointer came onto the row it is in, or left it, for a row that
    /// has a hover handler of its own; see [`play_on_hover`].
    pub fn hovered(&self, on: bool, cx: &mut App) {
        self.0.hovered(on, cx);
    }
}

/// Plays the moving ones of `pictures` while the pointer is on `row`.
pub fn play_on_hover<'a, E: StatefulInteractiveElement>(
    row: E,
    pictures: impl IntoIterator<Item = &'a AvatarPicture>,
) -> E {
    let pictures: Vec<AvatarPicture> = pictures.into_iter().cloned().collect();
    if pictures.is_empty() {
        return row;
    }
    row.on_hover(move |on, _, cx| {
        for p in &pictures {
            p.hovered(*on, cx);
        }
    })
}

/// Someone's picture in a circle, or the first letter of their name.
#[derive(IntoElement)]
pub struct Avatar {
    name: SharedString,
    size: Pixels,
    picture: Option<AvatarPicture>,
    ring: Option<Hsla>,
    status: Option<(UserStatus, Hsla)>,
}

impl Avatar {
    /// The avatar of `name` at `size`.
    pub fn new(name: impl Into<SharedString>, size: Pixels) -> Self {
        Self {
            name: name.into(),
            size,
            picture: None,
            ring: None,
            status: None,
        }
    }

    /// Their picture; the letter shows until it is there.
    #[must_use]
    pub fn picture(mut self, picture: Option<AvatarPicture>) -> Self {
        self.picture = picture;
        self
    }

    /// Draws the presence dot, cut out of `surface` (the colour behind it).
    #[must_use]
    pub fn status(mut self, status: UserStatus, surface: Hsla) -> Self {
        self.status = Some((status, surface));
        self
    }

    /// Draws a ring (speaking).
    #[must_use]
    pub fn ring(mut self, color: Hsla) -> Self {
        self.ring = Some(color);
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to a small positive size"
        )]
        let side = (f32::from(self.size) * window.scale_factor())
            .ceil()
            .clamp(1., 1024.) as u32;
        let view = window.current_view();
        let picture = self
            .picture
            .and_then(|AvatarPicture(p)| Some((p.image(side, view, cx)?, p)));
        let t = Theme::of(cx);
        div()
            .flex_none()
            .size(self.size)
            .rounded_full()
            .relative()
            .map(|d| match picture {
                Some((image, from)) => d.child(
                    gpui::img(image)
                        .debug_selector(|| format!("avatar-{}", from.place()))
                        .size_full()
                        .rounded_full()
                        .object_fit(ObjectFit::Cover),
                ),
                None => d
                    .bg(avatar_color(&self.name))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(t.colors.on_fill)
                    .font_weight(FontWeight::BOLD)
                    .text_size(self.size * 0.4)
                    .child(avatar_initial(&self.name)),
            })
            .when_some(self.ring, |d, c| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded_full()
                        .border_2()
                        .border_color(c),
                )
            })
            .when_some(self.status, |d, (status, surface)| {
                let dot = (self.size * 0.3).max(px(10.));
                d.child(
                    div()
                        .absolute()
                        .right(px(-2.))
                        .bottom(px(-2.))
                        .size(dot)
                        .rounded_full()
                        .border_2()
                        .border_color(surface)
                        .bg(status_color(status, &t.colors)),
                )
            })
    }
}
