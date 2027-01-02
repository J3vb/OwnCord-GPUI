//! The rows of the channel tree: a category's header, a channel, and a
//! followed thread under its channel.
//!
//! Sizes and colours follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/server-tree.css` and `muted-channels.css`.

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, div, linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px,
};

use super::ChannelGlyph;
use super::tree::{tree_line, under_channel};
use crate::channel_icon::ChannelIcon;
use crate::kit::{IconName, icon, mention_pill};
use crate::row_focus::RowHandle;
use crate::server_marks::Ground;
use crate::text::{Key, Text, UserText};
use crate::theme::{Colors, Theme};

/// A category header in the channel tree.
#[derive(IntoElement)]
pub struct CategoryHeader {
    label: SharedString,
    folded: bool,
    action: Option<AnyElement>,
}

impl CategoryHeader {
    /// A header showing a server-provided category name.
    pub fn named(name: UserText) -> Self {
        Self {
            label: name.0,
            folded: false,
            action: None,
        }
    }

    /// A header with catalog text (the synthetic Voice group).
    pub fn text(text: Text) -> Self {
        Self {
            label: text.resolve(),
            folded: false,
            action: None,
        }
    }

    /// Whether its channels are folded away (the arrow points right).
    #[must_use]
    pub fn folded(mut self, folded: bool) -> Self {
        self.folded = folded;
        self
    }

    /// Adds a button at the right end, shown with the pointer on the header.
    #[must_use]
    pub fn action(mut self, button: AnyElement) -> Self {
        self.action = Some(button);
        self
    }
}

impl RenderOnce for CategoryHeader {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let arrow = if self.folded {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        div()
            .min_h(t.layout.row(px(24.)))
            .px(px(6.))
            .py(px(2.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(t.text.xs)
            .line_height(px(20.))
            .font_weight(FontWeight::BOLD)
            .text_color(t.colors.text_muted)
            .child(icon(arrow).size(px(12.)).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.label.to_uppercase()),
            )
            .when(self.action.is_some(), |d| d.group("category-header"))
            .children(self.action.map(|a| {
                let shown = |s: gpui::StyleRefinement| s.visible();
                // Nothing hovers under a finger.
                let hides = !t.layout.touch;
                div()
                    .flex_none()
                    .when(hides, |d| {
                        d.invisible().group_hover("category-header", shown)
                    })
                    .child(a)
            }))
    }
}

/// A click handler with no event data.
pub type ClickHandler = Box<dyn Fn(&mut Window, &mut App)>;

/// One channel in the tree.
#[derive(IntoElement)]
pub struct ChannelRowView {
    id: ElementId,
    name: SharedString,
    icon: ChannelIcon,
    ground: Option<Hsla>,
    grouped: bool,
    active: bool,
    unread: bool,
    mentions: u32,
    muted: bool,
    in_call: bool,
    frozen: bool,
    after_name: Option<AnyElement>,
    trailing: Vec<AnyElement>,
    hint: Option<SharedString>,
    on_click: Option<ClickHandler>,
    focus: Option<RowHandle>,
}

impl ChannelRowView {
    /// A row for channel `name`.
    pub fn new(id: impl Into<ElementId>, name: UserText, icon: impl Into<ChannelIcon>) -> Self {
        Self {
            id: id.into(),
            name: name.0,
            icon: icon.into(),
            ground: None,
            grouped: true,
            active: false,
            unread: false,
            mentions: 0,
            muted: false,
            in_call: false,
            frozen: false,
            after_name: None,
            trailing: Vec::new(),
            hint: None,
            on_click: None,
            focus: None,
        }
    }

    /// The colour under the row, when it is not in the sidebar.
    #[must_use]
    pub fn ground(mut self, color: Hsla) -> Self {
        self.ground = Some(color);
        self
    }

    /// Whether the row is in a group with a name, whose line it hangs from.
    #[must_use]
    pub fn grouped(mut self, grouped: bool) -> Self {
        self.grouped = grouped;
        self
    }

    /// Dims the name of a muted channel.
    #[must_use]
    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    /// Unread messages (bright name and a dot) and the mention count (a red
    /// pill).
    #[must_use]
    pub fn unread(mut self, unread: bool, mentions: u32) -> Self {
        self.unread = unread || mentions > 0;
        self.mentions = mentions;
        self
    }

    /// Marks the voice channel of the user's call (UI-65).
    #[must_use]
    pub fn in_call(mut self, in_call: bool) -> Self {
        self.in_call = in_call;
        self
    }

    /// Dims the row of a voice channel nobody can join now.
    #[must_use]
    pub fn frozen(mut self, frozen: bool) -> Self {
        self.frozen = frozen;
        self
    }

    /// Something small right behind the name.
    #[must_use]
    pub fn after_name(mut self, e: AnyElement) -> Self {
        self.after_name = Some(e);
        self
    }

    /// Adds something small at the right end, after what is there.
    #[must_use]
    pub fn trailing(mut self, e: AnyElement) -> Self {
        self.trailing.push(e);
        self
    }

    /// What the row says on hover.
    #[must_use]
    pub fn hint(mut self, text: SharedString) -> Self {
        self.hint = Some(text);
        self
    }

    /// Marks the open channel.
    #[must_use]
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// The keyboard's place on the row, in the list it is of.
    #[must_use]
    pub fn focus(mut self, focus: RowHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    /// The click handler.
    #[must_use]
    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }

    /// How far the unread dot is left of the row: in the margin of the list,
    /// for a thread too.
    fn dot_left(&self) -> f32 {
        match (self.icon.glyph == ChannelGlyph::Thread, self.grouped) {
            (true, true) => -31.,
            (true, false) => -20.,
            (false, true) => -9.,
            (false, false) => 2.,
        }
    }
}

/// The part of the open channel's row that is tinted, from the left.
const TINTED: f32 = 0.7;

/// The ground of a row that is `(open, in the call, frozen)`, and under the
/// pointer. GPUI notes that the pointer left only for a row with a hover
/// style: without one this row would still look hovered once another is lit.
fn paint(
    row: Stateful<Div>,
    (active, in_call, frozen): (bool, bool, bool),
    tint: Hsla,
    c: &Colors,
) -> Stateful<Div> {
    let hovered = c.bg_hover;
    if active {
        row.bg(linear_gradient(
            90.,
            linear_color_stop(tint, 0.),
            linear_color_stop(tint.opacity(0.), TINTED),
        ))
        .hover(|s| s)
    } else if in_call {
        row.bg(c.bg_active).hover(|s| s)
    } else if frozen {
        row.opacity(0.5).hover(|s| s)
    } else {
        row.hover(move |s| s.bg(hovered))
    }
}

/// The line at the left of the open channel.
fn open_line(c: &Colors) -> Div {
    div()
        .debug_selector(|| "channel-open".into())
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(px(2.))
        .bg(c.accent_text)
}

/// The dot of unread messages, `left` px from the row's edge.
fn unread_dot(left: f32, c: &Colors) -> Div {
    let dot = div()
        .debug_selector(|| "channel-unread".into())
        .size(px(4.))
        .rounded_full()
        .bg(c.header_primary);
    div()
        .absolute()
        .left(px(left))
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(dot)
}

/// How often the user was mentioned, which the pointer spells out.
fn mentions(count: u32, cx: &App) -> impl IntoElement + use<> {
    let says = if count == 1 {
        Key::CountMentionOne
    } else {
        Key::CountMentions
    };
    let says = Text::new(says).arg("n", count.to_string());
    div()
        .id("channel-mentions")
        .flex_none()
        .tooltip(crate::kit::tooltip(says.resolve()))
        .child(mention_pill(count, cx))
}

impl RenderOnce for ChannelRowView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let thread = self.icon.glyph == ChannelGlyph::Thread;
        let hangs = thread || self.grouped;
        let bright = self.unread && !self.active;
        let dot = bright.then(|| self.dot_left());
        let tint = if t.adjust.high_contrast {
            c.bg_active
        } else {
            c.accent.opacity(0.16)
        };
        let base = self.ground.unwrap_or(c.bg_secondary);
        let ground = if self.active {
            Ground::new(base.blend(tint))
        } else if self.in_call {
            Ground::new(c.bg_active)
        } else {
            Ground::new(base).hover("channel-row", c.bg_hover)
        };
        let mark = self.icon.draw(if thread { 14. } else { 16. }, &ground, cx);
        let name = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(self.muted, |d| d.opacity(0.45))
                    .child(self.name),
            )
            .children(self.after_name);
        let row = div()
            .id(self.id)
            .group("channel-row")
            .relative()
            .pl(px(if hangs { 14. } else { 6. }))
            .pr(px(6.))
            .py(px(2.))
            .min_h(t.layout.row(px(24.)))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(if thread { t.text.sm } else { t.text.md })
            .line_height(px(20.))
            .text_color(if bright || self.active {
                c.header_primary
            } else {
                c.text_normal
            })
            .when(bright, |d| d.font_weight(FontWeight::SEMIBOLD))
            .cursor_pointer()
            .map(|d| paint(d, (self.active, self.in_call, self.frozen), tint, &c))
            .when(hangs, |d| d.child(tree_line(c.border_strong)))
            .when(self.active, |d| d.child(open_line(&c)))
            .when(self.in_call, |d| {
                d.child(
                    div()
                        .debug_selector(|| "channel-in-call".into())
                        .absolute()
                        .inset_0(),
                )
            })
            .when_some(dot, |d, left| d.child(unread_dot(left, &c)))
            .child(
                div()
                    .flex_none()
                    .w(px(16.))
                    .flex()
                    .justify_center()
                    .text_color(if self.active {
                        c.accent_text
                    } else {
                        c.channel_icon
                    })
                    .child(mark),
            )
            .child(name)
            .children(self.trailing)
            .children((self.mentions > 0).then(|| mentions(self.mentions, cx)))
            .when_some(self.hint, |d, text| d.tooltip(crate::kit::tooltip(text)))
            .when_some(self.focus, |d, focus| focus.on(d, cx))
            .when_some(self.on_click, |d, f| d.on_click(move |_, w, cx| f(w, cx)));
        if thread {
            under_channel(c.border_strong).child(row)
        } else {
            div().child(row)
        }
    }
}
