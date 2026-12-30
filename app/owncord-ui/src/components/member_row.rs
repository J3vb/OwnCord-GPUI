//! A member in the Buddies column (design UI-13).
//!
//! The look is ported from J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/members/buddies/buddiesRenderer.ts` and
//! `Client/src/styles/app/buddies.css`.

use gpui::{
    App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::UserStatus;

use super::{OnPerson, opens_person};
use crate::avatar::{Avatar, AvatarPicture, play_on_hover};
use crate::kit::{IconName, icon};
use crate::text::{Key, Text, UserText};
use crate::theme::Theme;

/// What the second line of a row says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberLine {
    /// The game they play.
    Game(SharedString),
    /// Their custom status.
    Status(SharedString),
    /// What they listen on.
    Song(SharedString),
}

/// Gives a row its place in the keyboard's way through the list.
type OnRow = Box<dyn FnOnce(Stateful<gpui::Div>, &App) -> Stateful<gpui::Div>>;

/// A member's row: the avatar with its presence dot, and two lines of a fixed
/// height, so that a row keeps its height whatever it says. The name has its
/// role colour, with a speaker after it for who is in a voice channel. The
/// rows of who is offline are dimmed.
#[derive(IntoElement)]
pub struct MemberRowView {
    id: ElementId,
    name: SharedString,
    status: UserStatus,
    color: Option<Hsla>,
    line: Option<MemberLine>,
    phone: bool,
    room: Option<SharedString>,
    picture: Option<AvatarPicture>,
    on_press: Option<OnPerson>,
    keyboard: Option<OnRow>,
}

impl MemberRowView {
    /// A row for `name`, offline until [`Self::status`] says otherwise.
    pub fn new(id: impl Into<ElementId>, name: UserText) -> Self {
        Self {
            id: id.into(),
            name: name.0,
            status: UserStatus::Offline,
            color: None,
            line: None,
            phone: false,
            room: None,
            picture: None,
            on_press: None,
            keyboard: None,
        }
    }

    /// Lets `f` give the row the focus of its list.
    #[must_use]
    pub fn keyboard(
        mut self,
        f: impl FnOnce(Stateful<gpui::Div>, &App) -> Stateful<gpui::Div> + 'static,
    ) -> Self {
        self.keyboard = Some(Box::new(f));
        self
    }

    /// What a click on the row does (their profile opens).
    #[must_use]
    pub fn on_press(mut self, f: Option<OnPerson>) -> Self {
        self.on_press = f;
        self
    }

    /// The member's picture.
    #[must_use]
    pub fn picture(mut self, picture: Option<AvatarPicture>) -> Self {
        self.picture = picture;
        self
    }

    /// The presence status.
    #[must_use]
    pub fn status(mut self, status: UserStatus) -> Self {
        self.status = status;
        self
    }

    /// The role colour of the name; `None` keeps the theme's.
    #[must_use]
    pub fn color(mut self, color: Option<Hsla>) -> Self {
        self.color = color;
        self
    }

    /// They are on the phone app.
    #[must_use]
    pub fn phone(mut self, phone: bool) -> Self {
        self.phone = phone;
        self
    }

    /// The line under the name.
    #[must_use]
    pub fn line(mut self, line: Option<MemberLine>) -> Self {
        self.line = line;
        self
    }

    /// The voice channel they are in.
    #[must_use]
    pub fn room(mut self, room: Option<UserText>) -> Self {
        self.room = room.map(|r| Text::new(Key::MemberInRoom).arg("room", r.0).resolve());
        self
    }
}

impl RenderOnce for MemberRowView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let away = matches!(self.status, UserStatus::Offline | UserStatus::Invisible);
        // From the text size, never below what the avatar needs.
        let (row, line) = (t.text.lg * 2.5, t.text.lg * 1.125);
        let (row, line) = (row.max(px(40.)), line.max(px(18.)));
        let half = || {
            div()
                .h(line)
                .line_height(line)
                .flex()
                .items_center()
                .overflow_hidden()
        };
        let name = half()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.md)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(self.color.unwrap_or(c.text_muted))
                    .child(self.name.clone()),
            )
            .children(self.room.map(|room| {
                div()
                    .id("in-voice")
                    .debug_selector(|| "member-in-voice".into())
                    .flex_none()
                    .ml(t.space.s1)
                    .text_color(c.text_muted)
                    .child(icon(IconName::Volume2).size(px(14.)))
                    .tooltip(crate::kit::tooltip(room))
            }));
        let says = half()
            .gap(t.space.s1)
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .map(|d| {
                let (mark, text) = match self.line {
                    Some(MemberLine::Game(text)) => (Some(IconName::Gamepad2), text),
                    Some(MemberLine::Song(text)) => (Some(IconName::Music), text),
                    Some(MemberLine::Status(text)) => (None, text),
                    None => return d,
                };
                d.children(mark.map(|m| icon(m).size(px(12.)).flex_none()))
                    .child(div().min_w_0().truncate().child(text))
            });
        play_on_hover(div().id(self.id), self.picture.as_ref())
            .relative()
            .when_some(self.on_press, opens_person)
            .when_some(self.keyboard, |d, f| f(d, cx))
            .h(row)
            .mx(t.space.s1)
            .my(px(1.))
            .px(t.space.s2)
            .rounded(t.radius.panel)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .when(away, |d| d.opacity(0.3))
            .hover(move |s| s.bg(c.bg_hover))
            .child(
                Avatar::new(self.name, px(32.))
                    .picture(self.picture)
                    .status(self.status, c.bg_secondary)
                    .phone(self.phone),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(name)
                    .child(says),
            )
    }
}
