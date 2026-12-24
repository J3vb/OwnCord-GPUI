//! One message row and what belongs to it: the day divider above it and the
//! quote of the message it replies to, in each density's look.
//!
//! Sizes and colours follow the current client's styles (J3vb/OwnCord
//! `Client/src/styles/app/messages.css` `.message`, `.msg-avatar`,
//! `.msg-author`, `.msg-time`; `compact-mode.css`; `deck-chat.css` and
//! `Client/src/features/messaging/message-list/logGutter.ts` for Log).

use gpui::{
    AnyElement, App, DefiniteLength, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    relative,
};

use owncord_client::types::Byline;

use crate::avatar::{Avatar, AvatarPicture};
use crate::components::{AuthorTag, ClickHandler, HoverBar, HoverSlot, OnPerson, opens_person};
use crate::row_focus::{pressable_if, stops};
use crate::text::{Key, Text, UserText};
use crate::theme::{Density, Theme, ThemeTokens};

/// How a list draws its rows now: the user's density, as far as the list's
/// place and width allow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowLook {
    /// Avatar, name and time over the text.
    #[default]
    Cosy,
    /// A small avatar, the time before the name, smaller text.
    Compact,
    /// Time, avatar, name and text on one line.
    Log,
    /// Log on a narrow list: no avatar, a shorter name.
    LogTight,
}

/// A main list at least this wide takes full Log, and keeps it until it is
/// narrower than the second number, so a small drag never flips it back and
/// forth. Below that comes the tight step, with its own two.
const LOG_FULL: (f32, f32) = (560., 544.);
const LOG_FIT: (f32, f32) = (360., 344.);

impl RowLook {
    /// One of the two Log looks.
    #[must_use]
    pub fn is_log(self) -> bool {
        matches!(self, Self::Log | Self::LogTight)
    }

    /// The look of a list `width` wide that is drawn in `self` now. Log is
    /// for the main chat (`main`); other lists stay Cosy. A width of 0 (not
    /// laid out yet) counts as wide enough.
    #[must_use]
    pub fn settle(self, density: Density, main: bool, width: Pixels) -> Self {
        let width = f32::from(width);
        let at_least = |(enter, leave): (f32, f32), had: bool| {
            width <= 0. || width >= if had { leave } else { enter }
        };
        match density {
            Density::Compact => Self::Compact,
            Density::Log if main && at_least(LOG_FULL, self == Self::Log) => Self::Log,
            Density::Log if main && at_least(LOG_FIT, self.is_log()) => Self::LogTight,
            Density::Cosy | Density::Log => Self::Cosy,
        }
    }
}

/// One message row: the body, with author, avatar and time when it starts
/// a group.
#[derive(IntoElement)]
pub struct MessageRowView {
    author: SharedString,
    author_color: Option<Hsla>,
    body: AnyElement,
    time: SharedString,
    starts_group: bool,
    day: Option<SharedString>,
    new_line: bool,
    tag: Option<AuthorTag>,
    highlight: bool,
    detail: Option<(ElementId, SharedString)>,
    author_tip: Option<(ElementId, SharedString)>,
    on_author: Option<OnPerson>,
    picture: Option<AvatarPicture>,
    reply: Option<AnyElement>,
    footer: Option<AnyElement>,
    toolbar: Option<HoverSlot>,
    picked: bool,
    lit: bool,
    look: RowLook,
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
            author_color: None,
            body: body.into_any_element(),
            time,
            starts_group,
            day: None,
            new_line: false,
            tag: None,
            highlight: false,
            detail: None,
            author_tip: None,
            on_author: None,
            picture: None,
            reply: None,
            footer: None,
            toolbar: None,
            picked: false,
            lit: false,
            look: RowLook::Cosy,
        }
    }

    /// How the row is laid out. In any look but Cosy a group head's `time`
    /// is the clock time alone, as in the rows after it.
    #[must_use]
    pub fn look(mut self, look: RowLook) -> Self {
        self.look = look;
        self
    }

    /// The author's name colour ([`Theme::name_color`]); `None` keeps the
    /// theme's.
    #[must_use]
    pub fn author_color(mut self, color: Option<Hsla>) -> Self {
        self.author_color = color;
        self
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
        self.toolbar = Some(HoverSlot::new(id.into(), build));
        self
    }

    /// Marks the message the keyboard is on: it looks as under the pointer,
    /// with its bar.
    #[must_use]
    pub fn picked(mut self, picked: bool) -> Self {
        self.picked = picked;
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

    /// Its menu is open: the row stays lit, with a line around it.
    #[must_use]
    pub fn lit(mut self, lit: bool) -> Self {
        self.lit = lit;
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

    /// What a click on the author's name or picture does (their profile
    /// opens). The name needs its [`Self::author_tip`].
    #[must_use]
    pub fn on_author(mut self, f: Option<OnPerson>) -> Self {
        self.on_author = f;
        self
    }

    /// The author's picture.
    #[must_use]
    pub fn picture(mut self, picture: Option<AvatarPicture>) -> Self {
        self.picture = picture;
        self
    }

    /// Hovering the time shows `full` (the full date and time); `id` must be
    /// unique in the list.
    pub fn time_detail(mut self, id: impl Into<ElementId>, full: SharedString) -> Self {
        self.detail = Some((id.into(), full));
        self
    }
}

pub(crate) const ROW_GROUP: &str = "message-row";

/// The line with a day's name that opens a day in a message list; a label
/// in a box before one line in the Log looks.
pub fn day_divider(
    label: SharedString,
    look: RowLook,
    t: &ThemeTokens,
) -> impl IntoElement + use<> {
    let c = t.colors;
    let line = || div().flex_1().h(px(1.)).bg(c.border);
    let row = div()
        .flex()
        .items_center()
        .ml(t.space.s4)
        .mr(t.layout.message_content_right);
    if look.is_log() {
        return row
            .h(px(32.))
            .pt(px(4.))
            .gap(px(10.))
            .child(
                div()
                    .px(t.space.s2)
                    .py(px(1.))
                    .border_1()
                    .border_color(c.border_strong)
                    .rounded(t.radius.sm)
                    .bg(c.bg_secondary)
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.text_muted)
                    .child(SharedString::from(label.to_uppercase())),
            )
            .child(line());
    }
    let row = match look {
        RowLook::Compact => row.pt(px(4.)).pb(px(6.)),
        _ => row.mt(t.layout.message_group_spacing),
    };
    row.gap(t.space.s2)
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
    look: RowLook,
    t: &ThemeTokens,
) -> AnyElement {
    if day.is_none() && !new_line {
        return row.into_any_element();
    }
    div()
        .children(day.map(|label| day_divider(label, look, t)))
        .children(new_line.then(|| new_divider(t)))
        .child(row)
        .into_any_element()
}

/// The sizes a look draws a row with.
struct Metrics {
    /// The left edge of the text.
    left: Pixels,
    right: Pixels,
    /// Space above a row that starts a group, and one right under a day
    /// divider.
    head_space: Pixels,
    head_space_after_day: Pixels,
    head_height: Pixels,
    row_height: Pixels,
    text: Pixels,
    line_height: DefiniteLength,
    /// The avatar's left edge, distance from the row's top and size.
    avatar: Option<(Pixels, Pixels, Pixels)>,
}

/// Log: the list's own side padding and the row's left edge.
const LOG_INSET: f32 = 12.;
/// Log: the time column, the gap after it, the avatar with its gap and the
/// name.
const LOG_TIME: f32 = 72.;
const LOG_GAP: f32 = 8.;
const LOG_AVATAR: f32 = 18.;
const LOG_AVATAR_GAP: f32 = 7.;
/// Log: the row starts its text here; the tight step has no avatar and a
/// shorter name.
const LOG_GUTTER: f32 = 192.;
const LOG_TIGHT_GUTTER: f32 = 152.;

impl RowLook {
    fn metrics(self, t: &ThemeTokens) -> Metrics {
        let l = t.layout;
        match self {
            Self::Cosy => Metrics {
                left: l.message_content_left,
                right: l.message_content_right,
                head_space: l.message_group_spacing,
                head_space_after_day: t.space.s2,
                head_height: px(44.),
                row_height: px(22.),
                text: t.text.lg,
                line_height: relative(1.45),
                avatar: Some((t.space.s4, px(2.), l.avatar_size)),
            },
            Self::Compact => Metrics {
                left: l.message_content_left,
                right: t.space.s4,
                head_space: px(4.),
                head_space_after_day: px(4.),
                head_height: px(20.),
                row_height: px(16.),
                text: t.text.sm,
                line_height: relative(1.25),
                avatar: Some((px(40.), px(0.), px(24.))),
            },
            Self::Log | Self::LogTight => Metrics {
                left: px(LOG_INSET + self.log_gutter()),
                right: px(20.),
                head_space: px(6.),
                head_space_after_day: px(0.),
                head_height: px(25.),
                row_height: px(25.),
                text: t.text.md,
                line_height: relative(1.5),
                avatar: (self == Self::Log).then_some((
                    px(LOG_INSET + LOG_TIME + LOG_GAP),
                    px(3.),
                    px(LOG_AVATAR),
                )),
            },
        }
    }

    fn log_gutter(self) -> f32 {
        if self == Self::LogTight {
            LOG_TIGHT_GUTTER
        } else {
            LOG_GUTTER
        }
    }
}

/// The line around what a menu is open on, over a `relative` parent.
pub fn lit_line(cx: &App) -> gpui::Div {
    div()
        .debug_selector(|| "menu-lit".into())
        .absolute()
        .inset_0()
        .border(px(1.5))
        .border_color(Theme::of(cx).colors.accent)
}

impl RenderOnce for MessageRowView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let look = self.look;
        let m = look.metrics(t);
        let body = div()
            .text_size(m.text)
            .line_height(m.line_height)
            .child(self.body)
            .children(self.footer);
        let detail = self.detail;
        let time = move |d: gpui::Div| match detail {
            Some((id, full)) => d
                .id(id)
                .tooltip(crate::kit::tooltip(full))
                .into_any_element(),
            None => d.into_any_element(),
        };
        let author_tip = self.author_tip;
        let on_author = self.on_author;
        let on_name = on_author.clone();
        let named = move |d: gpui::Div| match author_tip {
            Some((id, tip)) => d
                .id(id)
                .debug_selector(|| "message-author".into())
                .tooltip(crate::kit::tooltip(tip))
                .when_some(on_name, |d, f| {
                    opens_person(d.hover(gpui::Styled::underline), f)
                })
                .into_any_element(),
            None => d.into_any_element(),
        };
        let muted = c.text_muted;
        let name = div()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.author_color.unwrap_or(c.text_normal))
            .truncate();
        let clock = div()
            .text_size(t.text.xs)
            .text_color(muted)
            .child(self.time.clone());
        let row = div()
            .group(ROW_GROUP)
            .relative()
            .w_full()
            .pl(m.left)
            .pr(m.right)
            .py(px(2.))
            .map(|row| {
                if !self.highlight {
                    return row
                        .when(self.picked || self.lit, |d| d.bg(c.modifier_hover))
                        .hover(move |s| s.bg(c.modifier_hover));
                }
                row.bg(c.yellow.opacity(if self.lit { 0.12 } else { 0.08 }))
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
            .children(self.lit.then(|| lit_line(cx)))
            .children(self.toolbar.map(|bar| bar.shown(self.picked)));
        let row = if self.starts_group {
            let picture = self.picture;
            let avatar = m.avatar.map(|(left, top, size)| {
                let avatar = Avatar::new(self.author.clone(), size).picture(picture);
                let avatar = div()
                    .id("author-picture")
                    .debug_selector(|| "author-picture".into())
                    .rounded_full()
                    .when_some(on_author, opens_person)
                    .child(avatar);
                (left, top, avatar)
            });
            let row = row
                .mt(if self.day.is_some() || self.new_line {
                    m.head_space_after_day
                } else {
                    m.head_space
                })
                .min_h(m.head_height);
            if look.is_log() {
                // Too long for the name column: the name is in italics.
                let imported = self.tag.as_ref().is_some_and(AuthorTag::is_imported);
                let tag = self.tag.filter(|_| !imported);
                // Time, avatar and name sit in the gutter, on the text's
                // first line.
                let lead = if avatar.is_some() {
                    LOG_AVATAR + LOG_AVATAR_GAP
                } else {
                    0.
                };
                row.child(
                    div()
                        .absolute()
                        .left(px(LOG_INSET))
                        .top_0()
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .flex_none()
                                .w(px(LOG_TIME))
                                .overflow_hidden()
                                .flex()
                                .justify_end()
                                .child(time(clock)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .pl(px(LOG_GAP + lead))
                                .w(px(look.log_gutter() - LOG_TIME - LOG_GAP))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(named(
                                    name.min_w_0()
                                        .text_size(t.text.sm)
                                        .when(imported, |d| d.italic())
                                        .child(self.author),
                                ))
                                .children(tag),
                        ),
                )
                .children(
                    avatar.map(|(left, top, a)| div().absolute().left(left).top(top).child(a)),
                )
                .children(self.reply)
                .child(body)
                .into_any_element()
            } else {
                let compact = look == RowLook::Compact;
                let name = named(name.text_size(t.text.lg).child(self.author));
                let head = div().flex().items_baseline().gap(t.space.s2);
                let head = if compact {
                    head.child(time(clock.flex_none()))
                        .child(name)
                        .children(self.tag)
                } else {
                    head.child(name).children(self.tag).child(time(clock))
                };
                row.children(self.reply)
                    .child(
                        div()
                            .relative()
                            .children(avatar.map(|(left, top, a)| {
                                div().absolute().left(left - m.left).top(top).child(a)
                            }))
                            .child(head),
                    )
                    .child(body)
                    .into_any_element()
            }
        } else {
            // The time sits in the gutter. Where it shows on hover only it is
            // drawn transparent, so the row's height never depends on hover.
            let gutter = div().absolute().top(px(6.)).flex();
            let gutter = match look {
                RowLook::Cosy => gutter.left_0().w(m.left).justify_center(),
                RowLook::Compact => gutter.top(px(3.)).left_0().w(px(64.)).justify_end(),
                RowLook::Log | RowLook::LogTight => gutter
                    .top(px(4.))
                    .left(px(LOG_INSET))
                    .w(px(LOG_TIME))
                    .justify_end(),
            };
            let hover_only = look != RowLook::Compact;
            row.min_h(m.row_height)
                .child(
                    gutter.child(time(
                        div()
                            .text_size(if look == RowLook::Cosy {
                                t.text.xxs
                            } else {
                                t.text.xs
                            })
                            .text_color(muted)
                            .when(hover_only, |d| {
                                d.text_color(gpui::transparent_black())
                                    .group_hover(ROW_GROUP, move |s| s.text_color(muted))
                            })
                            .child(self.time),
                    )),
                )
                .child(body)
                .into_any_element()
        };
        under_dividers(row, self.day, self.new_line, look, t)
    }
}

/// What a reply quotes (UI-26).
pub enum ReplyQuote {
    /// The original: its author and first line, or `None` text when it has
    /// only attachments.
    Live {
        /// The original's author.
        author: UserText,
        /// Whose name that is: anyone but a member gets a label.
        byline: Byline,
        /// Their picture.
        picture: Option<AvatarPicture>,
        /// Its first line.
        text: Option<UserText>,
    },
    /// The original's author is blocked: its words are not shown.
    Blocked,
    /// The original is not loaded; a click goes to it.
    Unloaded,
    /// The original is deleted.
    Deleted,
}

/// The quote above a reply (UI-26): a curved connector from the avatar
/// gutter, a 16 px avatar, the author and the original's first line.
#[derive(IntoElement)]
pub struct ReplyLine {
    quote: ReplyQuote,
    look: RowLook,
    on_click: Option<(ElementId, ClickHandler)>,
    /// Whether Tab stops at it.
    stops: bool,
}

impl ReplyLine {
    /// The quote of `quote`.
    pub fn new(quote: ReplyQuote) -> Self {
        Self {
            quote,
            look: RowLook::Cosy,
            on_click: None,
            stops: stops(),
        }
    }

    /// A click on the quote runs `f` (show the original).
    #[must_use]
    pub fn on_click(
        mut self,
        id: impl Into<ElementId>,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some((id.into(), Box::new(f)));
        self
    }

    /// The look of the row it is in; Log draws a bar instead of the
    /// connector.
    #[must_use]
    pub fn look(mut self, look: RowLook) -> Self {
        self.look = look;
        self
    }
}

impl RenderOnce for ReplyLine {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let m = self.look.metrics(t);
        // From the middle of the avatar column up and right to the quote.
        let connector = m
            .avatar
            .filter(|_| !self.look.is_log())
            .map(|(left, _, size)| {
                let middle = left + size / 2. - m.left;
                div()
                    .absolute()
                    .left(middle)
                    .top(px(9.))
                    .w(-middle - px(4.))
                    .h(px(10.))
                    .border_l_2()
                    .border_t_2()
                    .rounded_tl(px(6.))
                    .border_color(c.border_strong)
            });
        let line = div()
            .debug_selector(|| "reply-line".into())
            .relative()
            .h(px(18.))
            .flex()
            .items_center()
            .gap(t.space.s1)
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .children(connector)
            .when(self.look.is_log(), |d| {
                d.h(px(20.))
                    .mt(px(2.))
                    .px(t.space.s2)
                    .overflow_hidden()
                    .border_l_2()
                    .border_color(c.border_strong)
            });
        let words = |key: Key| {
            let words = Text::new(key).resolve();
            div().min_w_0().truncate().italic().child(words)
        };
        let line = match self.quote {
            ReplyQuote::Live {
                author,
                byline,
                picture,
                text,
            } => {
                let text = match text {
                    Some(text) => div().truncate().child(text.0),
                    None => div()
                        .italic()
                        .child(Text::new(Key::ReplyAttachment).resolve()),
                };
                line.child(Avatar::new(author.0.clone(), px(16.)).picture(picture))
                    .child(
                        div()
                            .debug_selector(|| "reply-author".into())
                            // A long name leaves room for the quoted text.
                            .flex_none()
                            .max_w(relative(0.5))
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(author.0),
                    )
                    .children(AuthorTag::of(&byline, "reply-author-tag"))
                    .child(text.min_w_0())
            }
            ReplyQuote::Blocked => line.child(words(Key::BlockedMessage)),
            ReplyQuote::Unloaded => line.child(words(Key::ReplyUnloaded)),
            ReplyQuote::Deleted => line.child(words(Key::ReplyDeleted)),
        };
        match self.on_click {
            Some((id, f)) => pressable_if(self.stops, line.id(id), cx)
                .cursor_pointer()
                .hover(|s| s.text_color(c.text_normal))
                .on_click(move |_, window, cx| f(window, cx))
                .into_any_element(),
            None => line.into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_needs_room_and_does_not_flip_on_a_small_drag() {
        let at = |look: RowLook, width: f32| look.settle(Density::Log, true, px(width));
        assert_eq!(at(RowLook::Cosy, 0.), RowLook::Log, "not laid out yet");
        assert_eq!(at(RowLook::Cosy, 560.), RowLook::Log);
        assert_eq!(at(RowLook::Log, 550.), RowLook::Log, "kept");
        assert_eq!(at(RowLook::LogTight, 550.), RowLook::LogTight, "not taken");
        assert_eq!(at(RowLook::Log, 543.), RowLook::LogTight);
        assert_eq!(at(RowLook::LogTight, 350.), RowLook::LogTight, "kept");
        assert_eq!(at(RowLook::Cosy, 350.), RowLook::Cosy, "not taken");
        assert_eq!(at(RowLook::Log, 343.), RowLook::Cosy);
        // Only the main chat is drawn in Log; Compact holds everywhere.
        let side = |d| RowLook::Cosy.settle(d, false, px(900.));
        assert_eq!(side(Density::Log), RowLook::Cosy);
        assert_eq!(side(Density::Compact), RowLook::Compact);
    }
}
