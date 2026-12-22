//! Shared composite components (section 10.3): rows the features compose.
//! Plain text only in step 1; rich text and images arrive with their lanes.
//!
//! Sizes and colours follow the current client's styles (J3vb/OwnCord
//! `Client/src/styles/app/sidebar.css` `.category`, `.channel-item`;
//! `messages.css` `.message`, `.msg-avatar`, `.msg-author`, `.msg-time`).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Edges, Element, ElementId, FontWeight,
    GlobalElementId, Hsla, InspectorElementId, InteractiveElement as _, IntoElement, LayoutId,
    ParentElement as _, Pixels, Position, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Style, Styled as _, Window, div, point,
    prelude::FluentBuilder as _, px, relative, size,
};

use owncord_client::types::{Byline, UserStatus};

use crate::kit::{IconName, icon};
use crate::text::{Key, Text, UserText};
use crate::theme::{Colors, Theme, ThemeTokens, avatar_color, avatar_initial};

/// The presence dot's colour: green online, yellow idle, red do not
/// disturb, grey otherwise (design UI-13).
pub fn status_color(status: UserStatus, c: &Colors) -> Hsla {
    match status {
        UserStatus::Online => c.green,
        UserStatus::Idle => c.yellow,
        UserStatus::Dnd => c.red,
        UserStatus::Invisible | UserStatus::Offline => c.interactive_muted,
    }
}

/// A letter avatar.
#[derive(IntoElement)]
pub struct Avatar {
    name: SharedString,
    size: gpui::Pixels,
    ring: Option<gpui::Hsla>,
    status: Option<(UserStatus, Hsla)>,
}

impl Avatar {
    /// The avatar of `name` at `size`.
    pub fn new(name: impl Into<SharedString>, size: gpui::Pixels) -> Self {
        Self {
            name: name.into(),
            size,
            ring: None,
            status: None,
        }
    }

    /// Draws the presence dot, cut out of `surface` (the colour behind it).
    #[must_use]
    pub fn status(mut self, status: UserStatus, surface: Hsla) -> Self {
        self.status = Some((status, surface));
        self
    }

    /// Draws a ring (speaking).
    #[must_use]
    pub fn ring(mut self, color: gpui::Hsla) -> Self {
        self.ring = Some(color);
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        div()
            .flex_none()
            .size(self.size)
            .rounded_full()
            .bg(avatar_color(&self.name))
            .flex()
            .items_center()
            .justify_center()
            .text_color(t.colors.on_fill)
            .font_weight(FontWeight::BOLD)
            .text_size(self.size * 0.4)
            .relative()
            .when_some(self.ring, |d, c| d.border_2().border_color(c))
            .child(avatar_initial(&self.name))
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

/// The label beside the name of an author who is no member: BOT for a
/// webhook, IMPORTED for a message brought over from elsewhere (D-276). One
/// piece for every place that names an author: messages, search results and
/// the line above a reply.
#[derive(IntoElement)]
pub struct AuthorTag {
    id: ElementId,
    label: Key,
    title: Key,
}

impl AuthorTag {
    /// A webhook's label. `id` must be unique in its list: hovering the
    /// label says what it means.
    pub fn webhook(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: Key::TagWebhook,
            title: Key::TagWebhookTitle,
        }
    }

    /// The label of an imported message's author; `id` as in
    /// [`AuthorTag::webhook`].
    pub fn imported(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: Key::TagImported,
            title: Key::TagImportedTitle,
        }
    }

    /// The label for `byline`, `None` for a member.
    pub fn of(byline: &Byline, id: impl Into<ElementId>) -> Option<Self> {
        match byline {
            Byline::Member => None,
            Byline::Webhook { .. } => Some(Self::webhook(id)),
            Byline::Imported { .. } => Some(Self::imported(id)),
        }
    }
}

impl RenderOnce for AuthorTag {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        div()
            .id(self.id)
            .debug_selector(|| "author-tag".into())
            .flex_none()
            .px(t.space.s1)
            .rounded(t.radius.sm)
            .bg(c.bg_tertiary)
            .text_size(t.text.xxs)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.text_muted)
            .tooltip(crate::kit::tooltip(Text::new(self.title).resolve()))
            .child(Text::new(self.label).resolve())
    }
}

/// A category header in the channel tree.
#[derive(IntoElement)]
pub struct CategoryHeader {
    label: SharedString,
}

impl CategoryHeader {
    /// A header showing a server-provided category name.
    pub fn named(name: UserText) -> Self {
        Self { label: name.0 }
    }

    /// A header with catalog text (the synthetic Voice group).
    pub fn text(text: Text) -> Self {
        Self {
            label: text.resolve(),
        }
    }
}

impl RenderOnce for CategoryHeader {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        div()
            .pt(t.space.s4)
            .pr(t.space.s2)
            .pb(t.space.s1)
            .pl(t.space.s4)
            .flex()
            .items_center()
            .gap(t.space.s1)
            .text_size(t.text.xs)
            .font_weight(FontWeight::BOLD)
            .text_color(t.colors.text_faint)
            .child(icon(IconName::ChevronDown).size(px(12.)))
            .child(self.label.to_uppercase())
    }
}

/// A click handler with no event data.
pub type ClickHandler = Box<dyn Fn(&mut Window, &mut App)>;

/// What a channel row shows as its glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelGlyph {
    /// `#`.
    Text,
    /// A speaker.
    Voice,
}

/// One channel in the tree.
#[derive(IntoElement)]
pub struct ChannelRowView {
    id: ElementId,
    name: SharedString,
    glyph: ChannelGlyph,
    active: bool,
    unread: bool,
    mentions: u32,
    on_click: Option<ClickHandler>,
}

impl ChannelRowView {
    /// A row for channel `name`.
    pub fn new(id: impl Into<ElementId>, name: UserText, glyph: ChannelGlyph) -> Self {
        Self {
            id: id.into(),
            name: name.0,
            glyph,
            active: false,
            unread: false,
            mentions: 0,
            on_click: None,
        }
    }

    /// Unread messages (bright name and a pip) and the mention count (a red
    /// pill), as the current client's `.channel-item.unread`.
    #[must_use]
    pub fn unread(mut self, unread: bool, mentions: u32) -> Self {
        self.unread = unread || mentions > 0;
        self.mentions = mentions;
        self
    }

    /// Marks the open channel.
    #[must_use]
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// The click handler.
    #[must_use]
    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for ChannelRowView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let glyph: AnyElement = match self.glyph {
            ChannelGlyph::Text => div().child("#").into_any_element(),
            ChannelGlyph::Voice => icon(IconName::Volume2).size(px(16.)).into_any_element(),
        };
        let on_click = self.on_click;
        let bright = self.unread && !self.active;
        div()
            .id(self.id)
            .relative()
            .mx(t.space.s2)
            .my(px(1.))
            .px(t.space.s2)
            .py(px(6.))
            .min_h(px(24.))
            .rounded(t.radius.sm)
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(t.text.lg)
            .cursor_pointer()
            .map(|d| {
                if self.active {
                    d.bg(c.bg_active).text_color(c.header_primary)
                } else if bright {
                    d.text_color(c.header_primary)
                        .font_weight(FontWeight::SEMIBOLD)
                        .hover(move |s| s.bg(c.bg_hover))
                } else {
                    d.text_color(c.text_muted)
                        .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
                }
            })
            .when(bright, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(-t.space.s2)
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .w(px(4.))
                                .h(px(8.))
                                .rounded_r(px(4.))
                                .bg(c.header_primary),
                        ),
                )
            })
            .child(
                div()
                    .w(px(20.))
                    .flex()
                    .justify_center()
                    .text_color(c.channel_icon)
                    .child(glyph),
            )
            .child(div().flex_1().truncate().child(self.name))
            .when(self.mentions > 0, |d| {
                d.child(mention_pill(self.mentions, cx))
            })
            .when_some(on_click, |d, f| d.on_click(move |_, w, cx| f(w, cx)))
    }
}

/// A red mention count pill; past 99 it reads "99+".
pub fn mention_pill(count: u32, cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    let label: SharedString = if count > 99 {
        Text::new(Key::CountOver99).resolve()
    } else {
        count.to_string().into()
    };
    div()
        .flex_none()
        .min_w(px(16.))
        .h(px(16.))
        .px(px(4.))
        .rounded(t.radius.pill)
        .bg(t.colors.red)
        .flex()
        .items_center()
        .justify_center()
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.on_fill)
        .child(label)
}

/// A voice participant under its channel (option D).
#[derive(IntoElement)]
pub struct VoiceParticipantRow {
    id: ElementId,
    name: SharedString,
    speaking: bool,
}

impl VoiceParticipantRow {
    /// A participant row.
    pub fn new(id: impl Into<ElementId>, name: UserText, speaking: bool) -> Self {
        Self {
            id: id.into(),
            name: name.0,
            speaking,
        }
    }
}

impl RenderOnce for VoiceParticipantRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let mut avatar = Avatar::new(self.name.clone(), px(24.));
        if self.speaking {
            avatar = avatar.ring(t.colors.green);
        }
        div()
            .id(self.id)
            .ml(px(36.))
            .mr(t.space.s2)
            .py(px(3.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .text_size(t.text.md)
            .text_color(t.colors.text_muted)
            .child(avatar)
            .child(div().truncate().child(self.name))
    }
}

/// A message's delivery state as the row shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// Stored.
    Delivered,
    /// Waiting for the server (dimmed).
    Pending,
    /// Failed: the row fades the body and says why under it (UI-50).
    Failed,
}

impl Delivery {
    /// The body text colour for this state.
    pub fn body_color(self, c: &crate::theme::Colors) -> Hsla {
        match self {
            Self::Delivered | Self::Failed => c.text_normal,
            Self::Pending => c.text_muted,
        }
    }
}

/// One message row: the body, with author, avatar and time when it starts
/// a group.
#[derive(IntoElement)]
pub struct MessageRowView {
    author: SharedString,
    body: AnyElement,
    time: SharedString,
    starts_group: bool,
    day: Option<SharedString>,
    new_line: bool,
    tag: Option<AuthorTag>,
    highlight: bool,
    detail: Option<(ElementId, SharedString)>,
    author_tip: Option<(ElementId, SharedString)>,
    reply: Option<AnyElement>,
    footer: Option<AnyElement>,
    toolbar: Option<HoverSlot>,
}

impl MessageRowView {
    /// A row. `body` is the drawn content (a `RichTextView`); `time` is the
    /// formatted time (`Today at 18:02` for a group head, `18:02` for the
    /// rest, which show it on hover).
    pub fn new(
        author: UserText,
        body: impl IntoElement,
        time: SharedString,
        starts_group: bool,
    ) -> Self {
        Self {
            author: author.0,
            body: body.into_any_element(),
            time,
            starts_group,
            day: None,
            new_line: false,
            tag: None,
            highlight: false,
            detail: None,
            author_tip: None,
            reply: None,
            footer: None,
            toolbar: None,
        }
    }

    /// The hover bar at the row's top right, shown while the pointer is over
    /// the row. `build` runs only then (and while the bar's menu is open), so
    /// a list full of rows lays out one bar and not one per row. `id` must be
    /// unique in the list.
    pub fn toolbar(
        mut self,
        id: impl Into<ElementId>,
        build: impl FnOnce(&mut App) -> Option<HoverBar> + 'static,
    ) -> Self {
        self.toolbar = Some(HoverSlot {
            id: id.into(),
            build: Some(Box::new(build)),
        });
        self
    }

    /// The quote of the message this row replies to, above its head (a
    /// [`ReplyLine`]); a reply always starts a group.
    pub fn reply(mut self, quote: Option<AnyElement>) -> Self {
        self.reply = quote;
        self
    }

    /// Content under the body (the [`ReactionChips`]).
    pub fn footer(mut self, footer: Option<AnyElement>) -> Self {
        self.footer = footer;
        self
    }

    /// A day divider labelled `label` above the row.
    pub fn day(mut self, label: Option<SharedString>) -> Self {
        self.day = label;
        self
    }

    /// The NEW line above the row (UI-51), under the day divider; the row
    /// then starts a group.
    pub fn new_line(mut self, on: bool) -> Self {
        self.new_line = on;
        self
    }

    /// The label beside the author's name.
    pub fn tag(mut self, tag: Option<AuthorTag>) -> Self {
        self.tag = tag;
        self
    }

    /// The row mentions the reader: it is tinted, with a bar at its left.
    pub fn highlight(mut self, on: bool) -> Self {
        self.highlight = on;
        self
    }

    /// What hovering the author's name says (their username).
    #[must_use]
    pub fn author_tip(mut self, id: impl Into<ElementId>, tip: UserText) -> Self {
        self.author_tip = Some((id.into(), tip.0));
        self
    }

    /// Hovering the time shows `full` (the full date and time); `id` must be
    /// unique in the list.
    pub fn time_detail(mut self, id: impl Into<ElementId>, full: SharedString) -> Self {
        self.detail = Some((id.into(), full));
        self
    }
}

const ROW_GROUP: &str = "message-row";

/// The line with a day's name that opens a day in a message list.
pub fn day_divider(label: SharedString, t: &ThemeTokens) -> impl IntoElement {
    let c = t.colors;
    let line = || div().flex_1().h(px(1.)).bg(c.border);
    div()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .mt(t.layout.message_group_spacing)
        .ml(t.space.s4)
        .mr(t.layout.message_content_right)
        .child(line())
        .child(
            div()
                .text_size(t.text.xs)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_muted)
                .child(label),
        )
        .child(line())
}

/// How a [`progress_ring`] is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingTone {
    /// The accent, with normal text.
    Accent,
    /// Danger, text included.
    Danger,
}

const RING: f32 = 26.;
const RING_LINE: f32 = 2.;

/// A small ring that is `fill` (0 to 1) full, clockwise from the top, with
/// `label` inside (UI-52).
pub fn progress_ring(
    fill: f32,
    label: SharedString,
    tone: RingTone,
    t: &ThemeTokens,
) -> impl IntoElement {
    let c = t.colors;
    let (line, text) = match tone {
        RingTone::Accent => (c.accent, c.text_normal),
        RingTone::Danger => (c.red, c.red),
    };
    let fill = fill.clamp(0., 1.);
    let full = fill >= 1.;
    div()
        .relative()
        .flex_none()
        .size(px(RING))
        .flex()
        .items_center()
        .justify_center()
        // Four characters only just fit.
        .text_size(px(if label.len() > 3 { 8.5 } else { 10. }))
        .text_color(text)
        // Its own element: a border is drawn over the children.
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded_full()
                .border_2()
                .border_color(if full { line } else { c.border_strong }),
        )
        .when(!full && fill > 0., |d| {
            d.child(
                gpui::canvas(
                    |_, _, _| {},
                    move |b, (), window, _| {
                        let r = (RING - RING_LINE) / 2.;
                        let mid = b.center();
                        let turn = fill * std::f32::consts::TAU;
                        let mut p = gpui::PathBuilder::stroke(px(RING_LINE));
                        p.move_to(gpui::point(mid.x, mid.y - px(r)));
                        p.arc_to(
                            gpui::point(px(r), px(r)),
                            px(0.),
                            fill > 0.5,
                            true,
                            gpui::point(mid.x + px(r * turn.sin()), mid.y - px(r * turn.cos())),
                        );
                        if let Ok(path) = p.build() {
                            window.paint_path(path, line);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
        })
        .child(label)
}

/// The line above the first message the reader has not seen (UI-51).
pub fn new_divider(t: &ThemeTokens) -> impl IntoElement {
    let c = t.colors;
    let line = || div().flex_1().h(px(1.)).bg(c.red);
    div()
        .debug_selector(|| "new-line".into())
        .flex()
        .items_center()
        .gap(t.space.s2)
        .pt(t.space.s2)
        .ml(t.space.s4)
        .mr(t.layout.message_content_right)
        .child(line())
        .child(
            div()
                .px(px(6.))
                .py(px(1.))
                .rounded(t.radius.sm)
                .bg(c.danger_fill)
                .text_color(c.on_fill)
                .text_size(t.text.xxs)
                .font_weight(FontWeight::BOLD)
                .child(Text::new(Key::NewLine).resolve()),
        )
        .child(line())
}

/// `row` under its day divider and the NEW line, where it has them.
pub fn under_dividers(
    row: impl IntoElement,
    day: Option<SharedString>,
    new_line: bool,
    t: &ThemeTokens,
) -> AnyElement {
    if day.is_none() && !new_line {
        return row.into_any_element();
    }
    div()
        .children(day.map(|label| day_divider(label, t)))
        .children(new_line.then(|| new_divider(t)))
        .child(row)
        .into_any_element()
}

impl RenderOnce for MessageRowView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let l = t.layout;
        let body = div()
            .text_size(t.text.lg)
            .line_height(relative(1.45))
            .child(self.body)
            .children(self.footer);
        let detail = self.detail.clone();
        let time = move |d: gpui::Div| match detail.clone() {
            Some((id, full)) => d
                .id(id)
                .tooltip(crate::kit::tooltip(full))
                .into_any_element(),
            None => d.into_any_element(),
        };
        let row = div()
            .group(ROW_GROUP)
            .relative()
            .w_full()
            .pl(l.message_content_left)
            .pr(l.message_content_right)
            .py(px(2.))
            .map(|row| {
                if !self.highlight {
                    return row.hover(move |s| s.bg(c.modifier_hover));
                }
                row.bg(c.yellow.opacity(0.08))
                    .hover(move |s| s.bg(c.yellow.opacity(0.12)))
                    .child(
                        div()
                            .debug_selector(|| "mention-row".into())
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(2.))
                            .bg(c.yellow),
                    )
            })
            .children(self.toolbar);
        let row = if self.starts_group {
            row.mt(if self.day.is_some() || self.new_line {
                t.space.s2
            } else {
                l.message_group_spacing
            })
            .min_h(px(44.))
            .children(self.reply)
            .child(
                div()
                    .relative()
                    .child(
                        div()
                            .absolute()
                            .left(t.space.s4 - l.message_content_left)
                            .top(px(2.))
                            .child(Avatar::new(self.author.clone(), l.avatar_size)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(t.space.s2)
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(t.text.lg)
                                    .text_color(c.text_normal)
                                    .truncate()
                                    .child(self.author)
                                    .map(|d| match self.author_tip {
                                        Some((id, tip)) => d
                                            .id(id)
                                            .tooltip(crate::kit::tooltip(tip))
                                            .into_any_element(),
                                        None => d.into_any_element(),
                                    }),
                            )
                            .children(self.tag)
                            .child(time(
                                div()
                                    .text_size(t.text.xs)
                                    .text_color(c.text_muted)
                                    .child(self.time.clone()),
                            )),
                    ),
            )
            .child(body)
            .into_any_element()
        } else {
            // The time sits in the avatar gutter and shows on hover only:
            // drawn transparent so the row's height never depends on hover.
            let muted = c.text_muted;
            row.min_h(px(22.))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .w(l.message_content_left)
                        .top(px(6.))
                        .flex()
                        .justify_center()
                        .child(time(
                            div()
                                .text_size(t.text.xxs)
                                .text_color(gpui::transparent_black())
                                .group_hover(ROW_GROUP, move |s| s.text_color(muted))
                                .child(self.time.clone()),
                        )),
                )
                .child(body)
                .into_any_element()
        };
        under_dividers(row, self.day, self.new_line, t)
    }
}

/// Placeholder rows while a conversation's first rows load (UI-07): an
/// avatar circle and two bars per row, at the bottom like the rows to come.
/// No spinner.
#[derive(IntoElement)]
pub struct MessageSkeleton;

/// (name bar, text bar) widths of the placeholder rows, top to bottom.
const SKELETON_ROWS: [(f32, f32); 6] = [
    (90., 210.),
    (66., 164.),
    (104., 238.),
    (80., 190.),
    (70., 150.),
    (96., 226.),
];

impl RenderOnce for MessageSkeleton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let fill = t.colors.bg_active;
        let l = t.layout;
        div()
            .debug_selector(|| "message-skeleton".into())
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .justify_end()
            .children(SKELETON_ROWS.iter().map(|&(name, text)| {
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s4)
                    .pl(t.space.s4)
                    .mt(l.message_group_spacing)
                    .child(
                        div()
                            .flex_none()
                            .size(l.avatar_size)
                            .rounded_full()
                            .bg(fill),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(t.space.s2)
                            .child(div().w(px(name)).h(px(10.)).rounded_full().bg(fill))
                            .child(div().w(px(text)).h(px(10.)).rounded_full().bg(fill)),
                    )
            }))
    }
}

/// A member in the member list (design UI-13): avatar with its presence
/// dot, the name in its role colour, a custom status or game line under it,
/// and a speaker for a member in a voice channel. Offline rows are dimmed.
#[derive(IntoElement)]
pub struct MemberRowView {
    id: ElementId,
    name: SharedString,
    status: UserStatus,
    color: Option<Hsla>,
    line: Option<SharedString>,
    in_voice: bool,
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
            in_voice: false,
        }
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

    /// The line under the name (custom status, else the game).
    #[must_use]
    pub fn line(mut self, line: Option<SharedString>) -> Self {
        self.line = line;
        self
    }

    /// Shows the speaker icon.
    #[must_use]
    pub fn in_voice(mut self, in_voice: bool) -> Self {
        self.in_voice = in_voice;
        self
    }
}

impl RenderOnce for MemberRowView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let away = matches!(self.status, UserStatus::Offline | UserStatus::Invisible);
        let name_color = self.color.unwrap_or(c.text_muted);
        div()
            .id(self.id)
            .mx(t.space.s2)
            .px(t.space.s2)
            .py(px(6.))
            .rounded(t.radius.sm)
            .flex()
            .items_center()
            .gap(t.space.s3)
            .text_size(t.text.lg)
            .hover(move |s| s.bg(c.bg_hover))
            .child(
                div().flex_none().when(away, |d| d.opacity(0.4)).child(
                    Avatar::new(self.name.clone(), px(32.)).status(self.status, c.bg_secondary),
                ),
            )
            .child(
                div()
                    .when(away, |d| d.opacity(0.5))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().text_color(name_color).child(self.name))
                    .when_some(self.line, |d, line| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(t.text.sm)
                                .text_color(c.text_muted)
                                .child(line),
                        )
                    }),
            )
            .when(self.in_voice, |d| {
                d.child(
                    div()
                        .id("in-voice")
                        .flex_none()
                        .text_color(c.text_muted)
                        .child(icon(IconName::Volume2).size(px(14.)))
                        .tooltip(crate::kit::tooltip(Text::new(Key::MemberInVoice).resolve())),
                )
            })
    }
}

/// A section label (`ONLINE — 3` style headers).
pub fn section_label(text: SharedString, cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    div()
        .px(t.space.s4)
        .pt(t.space.s4)
        .pb(t.space.s1)
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_faint)
        .child(text)
}

/// What a reply quotes (UI-26).
pub enum ReplyQuote {
    /// The original: its author and first line, or `None` text when it has
    /// only attachments.
    Live {
        /// The original's author.
        author: UserText,
        /// Its first line.
        text: Option<UserText>,
    },
    /// The original is deleted or not loaded.
    Deleted,
}

/// The quote above a reply (UI-26): a curved connector from the avatar
/// gutter, a 16 px avatar, the author and the original's first line.
#[derive(IntoElement)]
pub struct ReplyLine {
    quote: ReplyQuote,
}

impl ReplyLine {
    /// The quote of `quote`.
    pub fn new(quote: ReplyQuote) -> Self {
        Self { quote }
    }
}

/// The reply line's first line: up to the first line break.
pub fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

impl RenderOnce for ReplyLine {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let l = t.layout;
        // From the middle of the avatar column up and right to the quote.
        let gutter = l.message_content_left - t.space.s4;
        let connector = div()
            .absolute()
            .left(t.space.s4 + l.avatar_size / 2. - l.message_content_left)
            .top(px(9.))
            .w(gutter - l.avatar_size / 2. - px(4.))
            .h(px(10.))
            .border_l_2()
            .border_t_2()
            .rounded_tl(px(6.))
            .border_color(c.border_strong);
        let line = div()
            .debug_selector(|| "reply-line".into())
            .relative()
            .h(px(18.))
            .flex()
            .items_center()
            .gap(t.space.s1)
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(connector);
        match self.quote {
            ReplyQuote::Live { author, text } => {
                let text = match text {
                    Some(text) => div().truncate().child(text.0),
                    None => div()
                        .italic()
                        .child(Text::new(Key::ReplyAttachment).resolve()),
                };
                line.child(Avatar::new(author.0.clone(), px(16.)))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(author.0),
                    )
                    .child(text.min_w_0())
            }
            ReplyQuote::Deleted => {
                line.child(div().italic().child(Text::new(Key::ReplyDeleted).resolve()))
            }
        }
    }
}

/// One reaction under a message.
#[derive(Clone)]
pub struct Chip {
    /// The emoji (a Unicode emoji or a custom `:shortcode:`).
    pub emoji: SharedString,
    /// How many reacted.
    pub count: u32,
    /// The viewer is one of them.
    pub mine: bool,
}

/// Called with the index of the chip clicked.
pub type OnChip = std::rc::Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Builds the hover tooltip of the chip at the index.
pub type ChipTooltip = std::rc::Rc<dyn Fn(usize, &mut Window, &mut App) -> gpui::AnyView>;

/// The reaction chips under a message (UI-27): emoji and count, the
/// viewer's own outlined in the accent with a tinted fill. A click toggles
/// the viewer's reaction.
#[derive(IntoElement)]
pub struct ReactionChips {
    id: ElementId,
    chips: Vec<Chip>,
    on_click: Option<OnChip>,
    on_add: Option<OnPress>,
    tooltip: Option<ChipTooltip>,
}

impl ReactionChips {
    /// The chips of one message; `id` must be unique in the list.
    pub fn new(id: impl Into<ElementId>, chips: Vec<Chip>) -> Self {
        Self {
            id: id.into(),
            chips,
            on_click: None,
            on_add: None,
            tooltip: None,
        }
    }

    /// Hovering a chip shows the view `f` builds (who reacted).
    #[must_use]
    pub fn tooltip(mut self, f: ChipTooltip) -> Self {
        self.tooltip = Some(f);
        self
    }

    /// Clicks toggle the viewer's reaction; without it the chips only show.
    #[must_use]
    pub fn on_click(mut self, f: OnChip) -> Self {
        self.on_click = Some(f);
        self
    }

    /// Adds the + chip after the others ("Add Reaction"), which calls `f`.
    #[must_use]
    pub fn on_add(mut self, f: OnPress) -> Self {
        self.on_add = Some(f);
        self
    }
}

impl RenderOnce for ReactionChips {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let mut tint = c.accent;
        tint.a = 0.15;
        div()
            .flex()
            .flex_wrap()
            .gap(t.space.s1)
            .mt(t.space.s1)
            .children(self.chips.into_iter().enumerate().map(|(ix, chip)| {
                let chip_el = div()
                    .debug_selector(move || format!("reaction-chip-{ix}"))
                    .id(ElementId::NamedChild(
                        std::sync::Arc::new(self.id.clone()),
                        ix.to_string().into(),
                    ))
                    .h(px(24.))
                    .px(t.space.s2)
                    .flex()
                    .items_center()
                    .gap(t.space.s1)
                    .rounded(t.radius.md)
                    .border_1()
                    .text_size(t.text.sm)
                    .map(|d| {
                        if chip.mine {
                            d.border_color(c.accent).bg(tint).text_color(c.accent_text)
                        } else {
                            d.border_color(gpui::transparent_black())
                                .bg(c.bg_secondary)
                                .text_color(c.text_muted)
                        }
                    })
                    .child(chip.emoji)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(chip.count.to_string()),
                    );
                let chip_el = match &self.tooltip {
                    Some(f) => {
                        let f = std::rc::Rc::clone(f);
                        chip_el.tooltip(move |window, cx| f(ix, window, cx))
                    }
                    None => chip_el,
                };
                match &self.on_click {
                    Some(f) => {
                        let f = std::rc::Rc::clone(f);
                        chip_el
                            .cursor_pointer()
                            .hover(move |s| s.border_color(c.border_strong))
                            .on_click(move |_, window, cx| f(ix, window, cx))
                    }
                    None => chip_el,
                }
            }))
            .when_some(self.on_add, |d, f| {
                d.child(
                    div()
                        .debug_selector(|| "reaction-add".into())
                        .id(ElementId::NamedChild(
                            std::sync::Arc::new(self.id.clone()),
                            "add".into(),
                        ))
                        .h(px(24.))
                        .px(t.space.s2)
                        .flex()
                        .items_center()
                        .rounded(t.radius.md)
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .bg(c.bg_secondary)
                        .text_color(c.text_muted)
                        .cursor_pointer()
                        .hover(move |s| s.border_color(c.border_strong).text_color(c.text_normal))
                        .tooltip(crate::kit::tooltip(
                            Text::new(Key::MenuAddReaction).resolve(),
                        ))
                        .child(crate::kit::icon(IconName::FaceSlightlySmilingPlus).size(px(16.)))
                        .on_click(move |_, window, cx| f(window, cx)),
                )
            })
    }
}

type BuildBar = Box<dyn FnOnce(&mut App) -> Option<HoverBar>>;

/// Covers a message row and builds its [`HoverBar`] when the pointer is
/// inside, or while the bar's own menu is open (its state would be lost with
/// the bar, and the menu would close). The row redraws when its hover
/// changes, so the bar is there in the same frame.
struct HoverSlot {
    id: ElementId,
    build: Option<BuildBar>,
}

impl Element for HoverSlot {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            position: Position::Absolute,
            inset: Edges::all(px(0.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let menu_open = window.with_optional_element_state::<Rc<Cell<bool>>, _>(id, |state, _| {
            let state = state.flatten().unwrap_or_default();
            (Rc::clone(&state), Some(state))
        });
        if !menu_open.get() && !bounds.contains(&window.mouse_position()) {
            return None;
        }
        let mut bar = self.build.take().and_then(|build| build(cx))?;
        bar.menu_open = menu_open;
        let mut el = div()
            .invisible()
            .group_hover(ROW_GROUP, |s| s.visible())
            .child(bar)
            .into_any_element();
        let size = el.layout_as_root(
            size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
            window,
            cx,
        );
        let right = Theme::of(cx).space.s4;
        let origin = bounds.top_right() - point(size.width + right, px(16.));
        el.prepaint_at(origin, window, cx);
        Some(el)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        bar: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(bar) = bar {
            bar.paint(window, cx);
        }
    }
}

/// A hover bar button's handler.
type OnPress = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

/// One button of a [`HoverBar`].
pub struct HoverButton {
    id: ElementId,
    look: HoverLook,
    on_click: OnPress,
}

enum HoverLook {
    Emoji(SharedString, Text),
    Icon(IconName, Text),
}

impl HoverButton {
    /// A quick reaction with `emoji`, named `label` in its tooltip.
    pub fn emoji(
        id: impl Into<ElementId>,
        emoji: SharedString,
        label: Text,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            look: HoverLook::Emoji(emoji, label),
            on_click: std::rc::Rc::new(on_click),
        }
    }

    /// An icon button named `label`.
    pub fn icon(
        id: impl Into<ElementId>,
        icon: IconName,
        label: Text,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            look: HoverLook::Icon(icon, label),
            on_click: std::rc::Rc::new(on_click),
        }
    }
}

/// The floating bar over a hovered message (UI-25): quick reactions and
/// action icons, then More, which opens the message menu.
#[derive(IntoElement)]
pub struct HoverBar {
    buttons: Vec<HoverButton>,
    more: Option<(ElementId, MenuSource)>,
    menu_open: Rc<Cell<bool>>,
}

/// Builds the message menu when it opens.
pub type MenuSource = std::rc::Rc<dyn Fn(&App) -> Vec<crate::kit::MenuItem>>;

impl HoverBar {
    /// A bar of `buttons`.
    pub fn new(buttons: Vec<HoverButton>) -> Self {
        Self {
            buttons,
            more: None,
            menu_open: Rc::default(),
        }
    }

    /// Ends the bar with More, opening the menu `items` builds.
    #[must_use]
    pub fn more(mut self, id: impl Into<ElementId>, items: MenuSource) -> Self {
        self.more = Some((id.into(), items));
        self
    }
}

impl RenderOnce for HoverBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let menu_open = self.menu_open;
        div()
            .debug_selector(|| "hover-bar".into())
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(t.radius.md)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .shadow_md()
            .children(self.buttons.into_iter().map(|b| {
                let f = b.on_click;
                let selector = format!("hover-{}", b.id);
                match b.look {
                    HoverLook::Emoji(emoji, label) => div()
                        .debug_selector(move || selector.clone())
                        .id(b.id)
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(t.radius.sm)
                        .cursor_pointer()
                        .text_size(t.text.lg)
                        .hover(move |s| s.bg(c.modifier_hover))
                        .tooltip(crate::kit::tooltip(label.resolve()))
                        .on_click(move |_, window, cx| f(window, cx))
                        .child(emoji)
                        .into_any_element(),
                    HoverLook::Icon(icon, label) => div()
                        .debug_selector(move || selector.clone())
                        .child(
                            crate::kit::Button::icon(b.id, icon, label)
                                .small()
                                .on_click(move |window, cx| f(window, cx)),
                        )
                        .into_any_element(),
                }
            }))
            .when_some(self.more, |d, (id, items)| {
                d.child(
                    div().debug_selector(|| "hover-more".into()).child(
                        crate::kit::Button::icon(
                            id,
                            IconName::Ellipsis,
                            Text::new(Key::ActionMore),
                        )
                        .small()
                        .with_menu_from_tracked(
                            move |cx| items(cx),
                            move |open| menu_open.set(open),
                        ),
                    ),
                )
            })
    }
}
