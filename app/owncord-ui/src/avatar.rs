//! A person's or a group's picture: a circle with their picture, or with the
//! first letter of their name while there is none; and the banner of a
//! profile.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, BoxShadow, EntityId, FontWeight, Hsla, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, Pixels, RenderImage, RenderOnce, SharedString, Size,
    StatefulInteractiveElement, Styled as _, StyledImage as _, Window, div, point, px,
};
use owncord_client::types::UserStatus;

use crate::components::status_color;
use crate::theme::{Theme, avatar_color, avatar_initial};

/// What an [`Avatar`] draws, asked for when it is drawn. `owncord-services`
/// has the one that loads from a server.
pub trait AvatarImages {
    /// The picture for a box of `size` (width, height) physical pixels;
    /// `None` while it loads and when there is none to show. `view` draws
    /// it, and is drawn again when that changes. One that moves stands still
    /// while the window is not in use (`active`).
    fn image(
        &self,
        size: (u32, u32),
        active: bool,
        view: EntityId,
        cx: &mut App,
    ) -> Option<Arc<RenderImage>>;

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

/// How wide the ring of somebody who speaks is, outside their picture.
const RING: Pixels = px(2.);

/// Someone's picture in a circle, or the first letter of their name.
#[derive(IntoElement)]
pub struct Avatar {
    name: SharedString,
    size: Pixels,
    picture: Option<AvatarPicture>,
    ring: Option<Hsla>,
    status: Option<(UserStatus, Hsla)>,
    phone: bool,
    dot: Option<Pixels>,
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
            phone: false,
            dot: None,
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

    /// They are on the phone app: the dot of who is around is a phone.
    #[must_use]
    pub fn phone(mut self, phone: bool) -> Self {
        self.phone = phone;
        self
    }

    /// How wide the presence dot is, where it is not three tenths of the
    /// avatar.
    #[must_use]
    pub fn dot(mut self, side: Pixels) -> Self {
        self.dot = Some(side);
        self
    }

    /// Draws a ring around it, 2 px and a glow (speaking).
    ///
    /// After J3vb/OwnCord (AGPL-3.0) `Client/src/styles/app/sidebar.css`
    /// (`.voice-user-item.speaking .vu-avatar`).
    #[must_use]
    pub fn ring(mut self, color: Hsla) -> Self {
        self.ring = Some(color);
        self
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a small positive size"
)]
fn physical(side: Pixels, window: &Window) -> u32 {
    (f32::from(side) * window.scale_factor())
        .ceil()
        .clamp(1., 2048.) as u32
}

/// The strip on top of a profile: the user's banner, or their colour while
/// there is none.
#[derive(IntoElement)]
pub struct Banner {
    size: Size<Pixels>,
    color: Hsla,
    picture: Option<AvatarPicture>,
}

impl Banner {
    /// A strip of `size` in `color`, with `picture` over it once that is
    /// there.
    pub fn new(size: Size<Pixels>, color: Hsla, picture: Option<AvatarPicture>) -> Self {
        Self {
            size,
            color,
            picture,
        }
    }
}

impl RenderOnce for Banner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = (
            physical(self.size.width, window),
            physical(self.size.height, window),
        );
        let view = window.current_view();
        let picture = self.picture.and_then(|AvatarPicture(p)| {
            Some((p.image(size, window.is_window_active(), view, cx)?, p))
        });
        div()
            .flex_none()
            .w(self.size.width)
            .h(self.size.height)
            .bg(self.color)
            .children(picture.map(|(image, from)| {
                gpui::img(image)
                    .debug_selector(|| format!("banner-{}", from.place()))
                    .size_full()
                    .object_fit(ObjectFit::Cover)
            }))
    }
}

/// The status mark of somebody on the phone app, for a dot `side` wide: a
/// phone in the status colour, its screen and button in `surface`.
/// Proportions as J3vb/OwnCord (AGPL-3.0)
/// `Client/src/styles/app/member-list.css` (`.status-mobile`).
fn phone_mark(side: Pixels, fill: Hsla, surface: Hsla) -> gpui::Div {
    let (w, h) = (side * 1.2, side * 1.6);
    let (inner_w, inner_h) = (w - px(4.), h - px(4.));
    div()
        .debug_selector(|| "phone-mark".into())
        .absolute()
        .right(px(-3.))
        .bottom(px(-3.))
        .w(w)
        .h(h)
        .rounded(side * 0.3)
        .border_2()
        .border_color(surface)
        .bg(fill)
        .flex()
        .flex_col()
        .items_center()
        .pt(inner_h * 0.12)
        .gap(inner_h * 0.1)
        .child(
            div()
                .w(inner_w * 0.6)
                .h(inner_h * 0.52)
                .rounded(px(1.))
                .bg(surface),
        )
        .child(div().size(inner_w * 0.22).rounded_full().bg(surface))
}

impl RenderOnce for Avatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let side = physical(self.size, window);
        let view = window.current_view();
        let picture = self.picture.and_then(|AvatarPicture(p)| {
            Some((
                p.image((side, side), window.is_window_active(), view, cx)?,
                p,
            ))
        });
        let t = Theme::of(cx);
        div()
            .flex_none()
            .size(self.size)
            .rounded_full()
            .relative()
            .when_some(self.ring, |d, c| {
                // Behind the picture.
                d.shadow(vec![BoxShadow {
                    color: c.opacity(0.3),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(8.),
                    spread_radius: px(0.),
                    inset: false,
                }])
            })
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
                        .top(-RING)
                        .left(-RING)
                        .right(-RING)
                        .bottom(-RING)
                        .rounded_full()
                        .border(RING)
                        .border_color(c),
                )
            })
            .when_some(self.status, |d, (status, surface)| {
                let dot = self.dot.unwrap_or_else(|| (self.size * 0.3).max(px(10.)));
                let fill = status_color(status, &t.colors);
                if self.phone && status.is_present() {
                    return d.child(phone_mark(dot, fill, surface));
                }
                d.child(
                    div()
                        .absolute()
                        .right(px(-2.))
                        .bottom(px(-2.))
                        .size(dot)
                        .rounded_full()
                        .border_2()
                        .border_color(surface)
                        .bg(fill),
                )
            })
    }
}
