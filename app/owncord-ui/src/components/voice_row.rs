//! Somebody in a voice channel, under its row in the channel tree.
//!
//! Sizes and colours follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/server-tree.css`; the order of the icons
//! `Client/src/features/channels/voiceUserRow.view.ts`.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, Point, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::menu::ShowContextMenu;

use super::tree::{tree_line, under_channel};
use super::{ClickHandler, OnPerson, opens_person};
use crate::avatar::{Avatar, AvatarPicture, play_on_hover};
use crate::kit::{IconName, icon};
use crate::row_focus::RowHandle;
use crate::text::{Key, Text, UserText};
use crate::theme::{Theme, ThemeTokens};

/// A small icon at the right of a voice participant's row (UI-56).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParticipantMark {
    /// The glyph.
    pub icon: IconName,
    /// A moderator's doing: red.
    pub danger: bool,
    /// What it says on hover.
    pub tooltip: Option<Key>,
}

/// Gives `row` the box and the text of the small rows between the channels.
pub fn small_row(row: Div, t: &ThemeTokens) -> Div {
    row.min_h(t.layout.row(px(24.)))
        .pl(px(14.))
        .pr(px(6.))
        .py(px(2.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(t.text.md)
}

/// A voice participant under its channel.
#[derive(IntoElement)]
pub struct VoiceParticipantRow {
    id: ElementId,
    name: SharedString,
    speaking: bool,
    line: Option<(IconName, SharedString)>,
    own: bool,
    first: Vec<AnyElement>,
    marks: Vec<ParticipantMark>,
    end: Vec<AnyElement>,
    menu: Option<OpenMenu>,
    camera: bool,
    live: bool,
    on_click: Option<ClickHandler>,
    on_person: Option<OnPerson>,
    focus: Option<RowHandle>,
    picture: Option<AvatarPicture>,
}

/// Opens a menu at a window point.
type OpenMenu = Box<dyn Fn(Point<Pixels>, &mut Window, &mut App) + 'static>;

impl VoiceParticipantRow {
    /// A participant row.
    pub fn new(id: impl Into<ElementId>, name: UserText, speaking: bool) -> Self {
        Self {
            id: id.into(),
            name: name.0,
            speaking,
            line: None,
            own: false,
            first: Vec::new(),
            marks: Vec::new(),
            end: Vec::new(),
            menu: None,
            camera: false,
            live: false,
            on_click: None,
            on_person: None,
            focus: None,
            picture: None,
        }
    }

    /// The person's picture.
    #[must_use]
    pub fn picture(mut self, picture: Option<AvatarPicture>) -> Self {
        self.picture = picture;
        self
    }

    /// This is the user: the name is in the accent colour.
    #[must_use]
    pub fn own(mut self, own: bool) -> Self {
        self.own = own;
        self
    }

    /// A small line under the name.
    #[must_use]
    pub fn line(mut self, glyph: IconName, text: UserText) -> Self {
        self.line = Some((glyph, text.0));
        self
    }

    /// Adds something right behind the name, before every icon.
    #[must_use]
    pub fn first(mut self, e: AnyElement) -> Self {
        self.first.push(e);
        self
    }

    /// Adds something at the far right, after the icons.
    #[must_use]
    pub fn end(mut self, end: AnyElement) -> Self {
        self.end.push(end);
        self
    }

    /// Adds an icon after those of the camera and the screen.
    #[must_use]
    pub fn mark(mut self, mark: ParticipantMark) -> Self {
        self.marks.push(mark);
        self
    }

    /// A right click opens a menu where the pointer is.
    #[must_use]
    pub fn on_menu(mut self, f: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.menu = Some(Box::new(f));
        self
    }

    /// The keyboard's place on the row, in the list it is of.
    #[must_use]
    pub fn focus(mut self, focus: RowHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    /// The handler for a click (their video opens).
    #[must_use]
    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }

    /// What a click does without [`Self::on_click`] (their profile opens).
    #[must_use]
    pub fn on_person(mut self, f: OnPerson) -> Self {
        self.on_person = Some(f);
        self
    }

    /// Their camera is on, and they share their screen (UI-74).
    #[must_use]
    pub fn video(mut self, camera: bool, live: bool) -> Self {
        (self.camera, self.live) = (camera, live);
        self
    }
}

/// The red "LIVE" of a voice channel where someone shares their screen.
pub fn live_badge(cx: &App) -> Div {
    let t = Theme::of(cx);
    div()
        .debug_selector(|| "live-badge".into())
        .flex_none()
        .px(px(4.))
        .py(px(1.))
        .rounded(t.radius.sm)
        .bg(t.colors.danger_fill)
        .text_size(t.text.xxs)
        .line_height(px(14.))
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.on_fill)
        .child(Text::new(Key::Live).resolve())
}

/// An icon of a participant's row, called `name` in tests.
fn mark(name: &'static str, glyph: IconName, color: Hsla) -> Div {
    div()
        .debug_selector(move || name.into())
        .flex_none()
        .text_color(color)
        .child(icon(glyph).size(px(14.)))
}

/// Somebody's name, with a small `line` under it: what they play or listen to.
fn person_name(
    name: SharedString,
    own: bool,
    line: Option<(IconName, SharedString)>,
    t: &ThemeTokens,
) -> Div {
    let line = line.map(|(glyph, text)| {
        div()
            .debug_selector(|| "participant-line".into())
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(t.text.xs)
            .line_height(px(15.))
            .text_color(t.colors.text_muted)
            .child(icon(glyph).size(px(12.)).flex_none())
            .child(div().min_w_0().truncate().child(text))
    });
    div()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .truncate()
                .when(line.is_some(), |d| d.line_height(px(17.)))
                .when(own, |d| d.text_color(t.colors.accent_text))
                .child(name),
        )
        .children(line)
}

impl RenderOnce for VoiceParticipantRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let mut avatar = Avatar::new(self.name.clone(), px(18.)).picture(self.picture.clone());
        if self.speaking {
            avatar = avatar.ring(c.green);
        }
        let selector = self.id.to_string();
        let marks = self.marks.into_iter().enumerate().map(|(n, m)| {
            let color = if m.danger {
                c.text_danger
            } else {
                c.text_muted
            };
            (mark("participant-mark", m.icon, color).id(("participant-mark", n)))
                .when_some(m.tooltip, |d, key| {
                    d.tooltip(crate::kit::tooltip(Text::new(key).resolve()))
                })
        });
        let pressed = self.menu.is_some() || self.on_click.is_some() || self.on_person.is_some();
        let two_lines = self.line.is_some();
        let icons = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            // Beside the name, not between it and the line under it.
            .when(two_lines, |d| d.self_start().mt(px(3.)))
            .children(self.first)
            .when(self.camera, |d| {
                d.child(mark("participant-camera", IconName::Camera, c.text_muted))
            })
            .when(self.live, |d| {
                d.child(mark("participant-screen", IconName::Monitor, c.text_muted))
            })
            .children(marks)
            .children(self.end);
        let row = play_on_hover(small_row(div(), t).id(self.id), self.picture.as_ref())
            .debug_selector(move || selector)
            .relative()
            .line_height(px(20.))
            .text_color(c.text_normal)
            .when(pressed, |d| d.hover(move |s| s.bg(c.bg_hover)))
            .when_some(self.menu, |d, open| {
                let open = Rc::new(open);
                d.when_some(self.focus.as_ref(), |d, focus| {
                    let (open, at) = (open.clone(), focus.menu_point());
                    d.on_action(move |_: &ShowContextMenu, window, cx| open(at(), window, cx))
                })
                .child(crate::finger::finger_holds({
                    let open = open.clone();
                    move |at, window, cx| open(at, window, cx)
                }))
                .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                    cx.stop_propagation();
                    open(ev.position, window, cx);
                })
            })
            .when_some(self.focus, |d, focus| focus.on(d, cx))
            .child(tree_line(c.border_strong))
            .child(avatar)
            .child(person_name(self.name, self.own, self.line, t))
            .child(icons)
            .map(|d| match (self.on_click, self.on_person) {
                (Some(f), _) => d
                    .cursor_pointer()
                    .on_click(move |_, window, cx| f(window, cx)),
                (None, Some(person)) => opens_person(d, person),
                (None, None) => d,
            });
        under_channel(c.border_strong).child(row)
    }
}
