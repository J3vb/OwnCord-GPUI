//! Shared composite components (section 10.3): rows the features compose.
//! Plain text only in step 1; rich text and images arrive with their lanes.
//!
//! Sizes and colours follow the current client's styles (J3vb/OwnCord
//! `Client/src/styles/app/sidebar.css` `.category`, `.channel-item`;
//! `messages.css` `.message`, `.msg-avatar`, `.msg-author`, `.msg-time`).

use gpui::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px, relative,
};

use crate::kit::{IconName, icon};
use crate::text::{Text, UserText};
use crate::theme::{Theme, avatar_color, avatar_initial};

/// A letter avatar.
#[derive(IntoElement)]
pub struct Avatar {
    name: SharedString,
    size: gpui::Pixels,
    ring: Option<gpui::Hsla>,
}

impl Avatar {
    /// The avatar of `name` at `size`.
    pub fn new(name: impl Into<SharedString>, size: gpui::Pixels) -> Self {
        Self {
            name: name.into(),
            size,
            ring: None,
        }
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
            .when_some(self.ring, |d, c| d.border_2().border_color(c))
            .child(avatar_initial(&self.name))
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
            on_click: None,
        }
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
        div()
            .id(self.id)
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
                } else {
                    d.text_color(c.text_muted)
                        .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
                }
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
            .when_some(on_click, |d, f| d.on_click(move |_, w, cx| f(w, cx)))
    }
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
    /// Failed (danger colour).
    Failed,
}

impl Delivery {
    /// The body text colour for this state.
    pub fn body_color(self, c: &crate::theme::Colors) -> Hsla {
        match self {
            Self::Delivered => c.text_normal,
            Self::Pending => c.text_muted,
            Self::Failed => c.text_danger,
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
}

impl MessageRowView {
    /// A row. `body` is the drawn content (a `RichTextView`); `time` is the
    /// formatted time (`Today at 18:02` for a group head, `18:02` for the
    /// rest).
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
        }
    }
}

impl RenderOnce for MessageRowView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let l = t.layout;
        let body = div()
            .text_size(t.text.lg)
            .line_height(relative(1.45))
            .child(self.body);
        let row = div()
            .relative()
            .w_full()
            .pl(l.message_content_left)
            .pr(l.message_content_right)
            .py(px(2.))
            .hover(move |s| s.bg(c.modifier_hover));
        if self.starts_group {
            row.mt(l.message_group_spacing)
                .min_h(px(44.))
                .child(
                    div()
                        .absolute()
                        .left(t.space.s4)
                        .top(px(4.))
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
                                .child(self.author),
                        )
                        .child(
                            div()
                                .text_size(t.text.xs)
                                .text_color(c.text_muted)
                                .child(self.time),
                        ),
                )
                .child(body)
        } else {
            row.min_h(px(22.)).child(body)
        }
    }
}

/// A member in the member list.
#[derive(IntoElement)]
pub struct MemberRowView {
    id: ElementId,
    name: SharedString,
}

impl MemberRowView {
    /// A row for `name`.
    pub fn new(id: impl Into<ElementId>, name: UserText) -> Self {
        Self {
            id: id.into(),
            name: name.0,
        }
    }
}

impl RenderOnce for MemberRowView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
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
            .text_color(t.colors.text_muted)
            .child(Avatar::new(self.name.clone(), px(32.)))
            .child(div().truncate().child(self.name))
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
