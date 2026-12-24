//! What the icon of a server says about it, in its tab and in the lists of
//! servers (UI-172): a dot for unread messages, and a sign while nothing
//! comes from the server.

use gpui::{
    App, Div, Hsla, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _, px,
};

use crate::kit::{IconName, icon};
use crate::server_icon::ServerIcon;
use crate::theme::Theme;

/// Why nothing comes from a server in the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwaySign {
    /// There is no connection.
    Offline,
    /// The user has to do something first: sign in again, or look at its
    /// certificate.
    NeedsUser,
}

/// How much of its colour the icon of a server that is away keeps.
const AWAY_OPACITY: f32 = 0.52;

/// The icon of a server, dimmed while it is `away`.
pub fn dimmed(icon: ServerIcon, away: bool) -> Div {
    div()
        .flex_none()
        .when(away, |d| d.opacity(AWAY_OPACITY))
        .child(icon)
}

/// The icon of a server with its marks.
pub struct ServerFace {
    /// The server's key.
    pub key: SharedString,
    /// Its name.
    pub name: SharedString,
    /// How wide the icon is.
    pub size: f32,
    /// It has unread messages, and nothing else says so.
    pub unread: bool,
    /// Nothing comes from it.
    pub away: Option<AwaySign>,
}

impl ServerFace {
    /// The icon on `ground`.
    pub fn draw(self, ground: &Ground, cx: &App) -> Div {
        let Self {
            key,
            name,
            size,
            unread,
            away,
        } = self;
        div()
            .flex_none()
            .relative()
            .child(dimmed(
                ServerIcon::new(key.clone(), name, px(size)),
                away.is_some(),
            ))
            .when(unread, |d| {
                let key = key.clone();
                let mark = unread_mark(ground, cx);
                d.child(mark.debug_selector(move || format!("server-unread-{key}")))
            })
            .when_some(away, |d, sign| {
                let what = match sign {
                    AwaySign::Offline => "offline",
                    AwaySign::NeedsUser => "needs-you",
                };
                let mark = away_mark(sign, size, ground, cx);
                d.child(mark.debug_selector(move || format!("server-{what}-{key}")))
            })
    }
}

/// What the icon stands on; the marks cut themselves out with it.
#[derive(Debug, Clone)]
pub struct Ground {
    color: Hsla,
    /// The group that is hovered, and the ground then.
    hover: Option<(SharedString, Hsla)>,
}

impl Ground {
    /// A ground that stays `color`.
    pub fn new(color: Hsla) -> Self {
        Self { color, hover: None }
    }

    /// `over` lies on the ground while the group `name` is hovered.
    #[must_use]
    pub fn hover(mut self, name: impl Into<SharedString>, over: Hsla) -> Self {
        self.hover = Some((name.into(), self.color.blend(over)));
        self
    }

    /// `mark` in the colour of the ground.
    pub(crate) fn under(&self, mark: Div) -> Div {
        mark.bg(self.color)
            .when_some(self.hover.clone(), |d, (group, color)| {
                d.group_hover(group, move |s| s.bg(color))
            })
    }
}

/// The dot of unread messages on the upper corner of an icon.
pub fn unread_mark(ground: &Ground, cx: &App) -> Div {
    ground
        .under(div())
        .absolute()
        .top(px(-2.))
        .right(px(-2.))
        .size(px(8.))
        .p(px(1.))
        .rounded_full()
        .child(
            div()
                .size_full()
                .rounded_full()
                .bg(Theme::of(cx).colors.accent),
        )
}

/// The sign on the lower corner of an icon `size` wide: a cloud with a line
/// through it, or a yellow key.
pub fn away_mark(sign: AwaySign, size: f32, ground: &Ground, cx: &App) -> Div {
    let c = Theme::of(cx).colors;
    let (glyph, color) = match sign {
        AwaySign::Offline => (IconName::CloudOff, c.interactive_normal),
        AwaySign::NeedsUser => (IconName::KeyRound, c.text_warning),
    };
    // The hole grows slower than the icon: a small icon's sign can be seen.
    let hole = size * 0.4 + 10.;
    let out = px((hole - 2.) * -0.42);
    ground
        .under(div())
        .absolute()
        .right(out)
        .bottom(out)
        .size(px(hole))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(color)
        .child(icon(glyph).size(px(hole - 5.)))
}
