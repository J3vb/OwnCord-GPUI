//! The posts, in the layout the user chose (UI-92), as one virtual list.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ListState, ParentElement as _, Pixels, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, div, list, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, ThreadRow};
use owncord_ui::forum_tag::tag_mark;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Avatar, Button, ButtonKind, Key, Text, Theme, play_on_hover};
use owncord_viewmodel::{ForumFoot, ForumLayout, ForumPosts};

use crate::post::PostText;
use crate::view::ForumView;

/// The narrowest card.
const CARD: f32 = 260.;
/// The widest block of the feed.
const FEED: f32 = 760.;
/// Under this width the table has no room for its columns.
const TABLE: f32 = 460.;
/// The columns of the table beside the post's own.
const DOT: f32 = 12.;
const BY: f32 = 120.;
const REPLIES: f32 = 64.;
const LAST: f32 = 110.;

/// How a row is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// Columns.
    Table,
    /// Three short lines.
    Lines,
    /// So many cards beside each other.
    Cards(usize),
    /// A wide block.
    Feed,
}

impl Shape {
    /// The shape of `layout` in a pane `width` wide.
    pub(crate) fn of(layout: ForumLayout, width: Pixels) -> Self {
        let width = f32::from(width);
        match layout {
            ForumLayout::List if width > 0. && width < TABLE => Self::Lines,
            ForumLayout::List => Self::Table,
            ForumLayout::Reader => Self::Lines,
            ForumLayout::Feed => Self::Feed,
            ForumLayout::Cards => {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a small positive number"
                )]
                let fit = (width / (CARD + 12.)).max(1.) as usize;
                Self::Cards(fit)
            }
        }
    }
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum RowKey {
    /// A post.
    Post(ChannelId),
    /// Posts beside each other.
    Cards(Vec<ChannelId>),
    /// The heading over the archived ones.
    Older,
    /// What stands under the posts.
    Foot(Foot),
}

/// The last row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Foot {
    /// More is on its way, or is asked for once this row is in sight.
    Loading,
    /// A page did not come.
    Failed,
}

/// The rows of `posts`.
pub(crate) fn keys(posts: &ForumPosts, shape: Shape, foot: ForumFoot) -> Vec<RowKey> {
    let half = |rows: &[Arc<ThreadRow>]| -> Vec<RowKey> {
        match shape {
            Shape::Cards(beside) => (rows.chunks(beside.max(1)))
                .map(|r| RowKey::Cards(r.iter().map(|t| t.id).collect()))
                .collect(),
            _ => rows.iter().map(|t| RowKey::Post(t.id)).collect(),
        }
    };
    let mut keys = half(&posts.open);
    if !posts.archived.is_empty() {
        keys.push(RowKey::Older);
        keys.extend(half(&posts.archived));
    }
    match foot {
        ForumFoot::Loading | ForumFoot::More => keys.push(RowKey::Foot(Foot::Loading)),
        ForumFoot::Failed => keys.push(RowKey::Foot(Foot::Failed)),
        ForumFoot::End => {}
    }
    keys
}

/// A forum that shows no post.
pub(crate) fn empty(filtered: bool, may_post: bool, cx: &App) -> AnyElement {
    let title = if filtered {
        Key::ForumEmptyTags
    } else {
        Key::ForumEmpty
    };
    let t = *Theme::of(cx);
    div()
        .debug_selector(|| "forum-empty".into())
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(t.space.s2)
        .child(
            icon(IconName::MessageSquare)
                .size(px(32.))
                .text_color(t.colors.text_muted),
        )
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.header_primary)
                .child(Text::new(title).resolve()),
        )
        .children((may_post && !filtered).then(|| {
            div()
                .debug_selector(|| "forum-empty-hint".into())
                .text_color(t.colors.text_muted)
                .child(Text::new(Key::ForumEmptyHint).resolve())
        }))
        .into_any_element()
}

/// The names over the table's columns.
pub(crate) fn columns(cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let name = |key| Text::new(key).resolve().to_uppercase();
    div()
        .debug_selector(|| "forum-columns".into())
        .flex_none()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .mx(t.space.s3)
        .px(t.space.s3)
        .py(t.space.s2)
        .border_b_1()
        .border_color(t.colors.border)
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_faint)
        .child(div().flex_none().w(px(DOT)))
        .child(div().flex_1().min_w_0().child(name(Key::ForumColumnPost)))
        .child(cell(BY).child(name(Key::ForumColumnBy)))
        .child(
            cell(REPLIES)
                .text_right()
                .child(name(Key::ForumColumnReplies)),
        )
        .child(cell(LAST).text_right().child(name(Key::ForumColumnLast)))
        .into_any_element()
}

fn cell(width: f32) -> Div {
    div().flex_none().w(px(width)).truncate()
}

impl ForumView {
    pub(crate) fn list(
        &self,
        state: ListState,
        keys: Rc<Vec<RowKey>>,
        posts: Rc<ForumPosts>,
        shape: Shape,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        list(state, move |ix, _, cx| {
            let row = keys.get(ix).and_then(|key| {
                let view = me.upgrade()?;
                Some(view.read(cx).row(key, &posts, shape, &me, cx))
            });
            if keys.get(ix) == Some(&RowKey::Foot(Foot::Loading)) {
                // In sight: the next page, unless one is on its way.
                let me = me.clone();
                cx.defer(move |cx| drop(me.update(cx, |v, cx| v.load(cx))));
            }
            div().w_full().children(row).into_any_element()
        })
        .size_full()
        .into_any_element()
    }

    fn post(&self, id: ChannelId, posts: &ForumPosts, cx: &App) -> Option<PostText> {
        let t = (posts.open.iter().chain(&posts.archived)).find(|t| t.id == id)?;
        let (session, _) = self.place?;
        let board = self.board(cx);
        Some(PostText::of(
            t,
            session,
            board.as_deref(),
            &self.names,
            &self.models,
            cx,
        ))
    }

    fn row(
        &self,
        key: &RowKey,
        posts: &ForumPosts,
        shape: Shape,
        me: &WeakEntity<Self>,
        cx: &App,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let open = self.models.read(cx).navigator.read(cx).thread_panel();
        let draw = |id: &ChannelId| -> Option<Stateful<Div>> {
            let post = self.post(*id, posts, cx)?;
            Some(press(&post, open == Some(*id), shape, me, &t))
        };
        match key {
            RowKey::Older => older(&t),
            RowKey::Foot(foot) => foot_row(*foot, me, &t),
            RowKey::Post(id) => div()
                .when(shape == Shape::Feed, |d| {
                    d.w_full().max_w(px(FEED)).mx_auto().pt(t.space.s3)
                })
                .children(draw(id))
                .into_any_element(),
            RowKey::Cards(ids) => {
                let beside = match shape {
                    Shape::Cards(n) => n,
                    _ => 1,
                };
                let spare = beside.saturating_sub(ids.len());
                div()
                    .flex()
                    .gap(t.space.s3)
                    .pt(t.space.s3)
                    .children((ids.iter().filter_map(draw)).map(|d| {
                        let cell = div().flex_1().min_w_0().flex();
                        cell.child(d.flex_1().min_w_0())
                    }))
                    // The last row's cards are as wide as the others'.
                    .children((0..spare).map(|_| div().flex_1().min_w_0()))
                    .into_any_element()
            }
        }
    }
}

/// A post one can press.
fn press(
    post: &PostText,
    current: bool,
    shape: Shape,
    me: &WeakEntity<ForumView>,
    t: &ThemeTokens,
) -> Stateful<Div> {
    let c = t.colors;
    let (id, me) = (post.id, me.clone());
    let block = matches!(shape, Shape::Cards(_) | Shape::Feed);
    let row = div()
        .id(("forum-post", id.get().unsigned_abs()))
        .debug_selector(move || format!("forum-post-{id}"))
        .cursor_pointer()
        .focusable()
        .tab_index(0)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(c.focus_ring))
        .hover(move |s| s.bg(c.bg_hover))
        .map(|d| match (current, block) {
            (true, _) => d.bg(c.bg_active),
            (_, true) => d.bg(c.bg_secondary),
            _ => d,
        })
        .map(|d| {
            if block {
                d.rounded(t.radius.md)
            } else {
                // Over the line of the row above.
                d.mt(px(-1.)).border_color(c.border)
            }
        })
        .when(post.archived, |d| d.opacity(0.85))
        .on_click(move |_, _, cx| {
            drop(me.update(cx, |v, cx| v.open_post(id, cx)));
        });
    let row = play_on_hover(row, &post.picture);
    match shape {
        Shape::Table => table_row(row, post, t),
        Shape::Lines => lines_row(row, post, t),
        Shape::Cards(_) => card(row, post, t),
        Shape::Feed => feed_block(row, post, t),
    }
}

/// The title, a lock on a locked post, and its tags.
fn head(post: &PostText, size: Pixels, t: &ThemeTokens) -> Div {
    let c = t.colors;
    div()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .min_w_0()
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(size)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.header_primary)
                .child(post.title.clone()),
        )
        .when(post.locked, |d| {
            d.child(
                div()
                    .id(("forum-locked", post.id.get().unsigned_abs()))
                    .flex_none()
                    .tooltip(tooltip(Text::new(Key::ThreadLocked).resolve()))
                    .child(icon(IconName::Lock).size(px(12.)).text_color(c.text_muted)),
            )
        })
        .when(!post.tags.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .max_w(gpui::relative(0.55))
                    .overflow_hidden()
                    .flex()
                    .gap(t.space.s1)
                    .children(post.tags.iter().cloned().map(|tag| tag_mark(tag, t))),
            )
        })
}

fn preview(post: &PostText, lines: usize, t: &ThemeTokens) -> Div {
    div()
        .min_w_0()
        .map(|d| match lines {
            1 => d.truncate(),
            n => d.line_clamp(n),
        })
        .when(post.stand_in, |d| d.italic())
        .when(post.stand_in || lines == 1, |d| {
            d.text_color(t.colors.text_muted)
        })
        .text_size(t.text.sm)
        .child(post.preview.clone())
}

fn small(text: SharedString, t: &ThemeTokens) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(text)
}

/// "+3 new", on a followed post with replies the user did not read.
fn news(post: &PostText, t: &ThemeTokens) -> Option<Div> {
    let count = post.unread.filter(|n| *n > 0)?;
    let text = Text::new(Key::ForumNewReplies).arg("count", count.to_string());
    Some(
        div()
            .debug_selector({
                let id = post.id;
                move || format!("forum-new-{id}")
            })
            .flex_none()
            .text_size(t.text.xs)
            .font_weight(FontWeight::BOLD)
            .text_color(t.colors.header_primary)
            .child(text.resolve()),
    )
}

fn table_row(row: Stateful<Div>, post: &PostText, t: &ThemeTokens) -> Stateful<Div> {
    let c = t.colors;
    // Filled with something new, a ring when read, nothing on a post the
    // user does not follow.
    let dot = post.unread.map(|n| {
        div()
            .size(px(8.))
            .rounded_full()
            .border_1()
            .border_color(if n > 0 {
                c.header_primary
            } else {
                c.border_strong
            })
            .when(n > 0, |d| d.bg(c.header_primary))
    });
    row.flex()
        .items_center()
        .gap(t.space.s2)
        .px(t.space.s3)
        .py(t.space.s2)
        .child(div().flex_none().w(px(DOT)).children(dot))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(head(post, t.text.md, t))
                .child(preview(post, 1, t)),
        )
        .child(
            cell(BY)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .child(Avatar::new(post.author.clone(), px(20.)).picture(post.picture.clone()))
                .child(div().min_w_0().truncate().child(post.author.clone())),
        )
        .child(
            cell(REPLIES)
                .flex()
                .flex_col()
                .items_end()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(post.replies.to_string()),
                )
                .children(news(post, t)),
        )
        .child(cell(LAST).text_right().child(small(post.last.clone(), t)))
}

fn lines_row(row: Stateful<Div>, post: &PostText, t: &ThemeTokens) -> Stateful<Div> {
    row.flex()
        .flex_col()
        .gap(px(2.))
        .px(t.space.s3)
        .py(t.space.s2)
        .child(head(post, t.text.md, t))
        .child(preview(post, 1, t))
        .child(
            div()
                .flex()
                .gap(t.space.s2)
                .child(small(post.detail(), t))
                .children(news(post, t)),
        )
}

fn card(row: Stateful<Div>, post: &PostText, t: &ThemeTokens) -> Stateful<Div> {
    let c = t.colors;
    let by = if post.last.is_empty() {
        post.author.clone()
    } else {
        format!("{} \u{b7} {}", post.author, post.last).into()
    };
    row.flex()
        .flex_col()
        .gap(t.space.s1)
        .p(t.space.s3)
        .child(head(post, t.text.md, t))
        .child(preview(post, 3, t).flex_1().min_h(px(54.)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(t.space.s2)
                .pt(t.space.s2)
                .child(Avatar::new(post.author.clone(), px(20.)).picture(post.picture.clone()))
                .child(small(by, t).flex_1())
                .children(news(post, t))
                .child(
                    icon(IconName::MessageSquare)
                        .flex_none()
                        .size(px(14.))
                        .text_color(c.text_muted),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(t.text.sm)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text_muted)
                        .child(post.replies.to_string()),
                ),
        )
}

fn feed_block(row: Stateful<Div>, post: &PostText, t: &ThemeTokens) -> Stateful<Div> {
    row.flex()
        .items_start()
        .gap(t.space.s3)
        .p(t.space.s4)
        .child(Avatar::new(post.author.clone(), px(36.)).picture(post.picture.clone()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(t.space.s1)
                .child(head(post, t.text.lg, t))
                .child(preview(post, 6, t))
                .child(
                    div()
                        .flex()
                        .gap(t.space.s2)
                        .child(small(post.detail(), t))
                        .children(news(post, t)),
                ),
        )
}

fn older(t: &ThemeTokens) -> AnyElement {
    div()
        .debug_selector(|| "forum-older".into())
        .px(t.space.s3)
        .pt(t.space.s4)
        .pb(t.space.s1)
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(Text::new(Key::ForumOlder).resolve().to_uppercase())
        .into_any_element()
}

fn foot_row(foot: Foot, me: &WeakEntity<ForumView>, t: &ThemeTokens) -> AnyElement {
    let (key, name) = match foot {
        Foot::Loading => (Key::ForumLoading, "forum-loading"),
        Foot::Failed => (Key::ForumFailed, "forum-failed"),
    };
    let me = me.clone();
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(t.space.s2)
        .p(t.space.s3)
        .child(
            div()
                .debug_selector(move || name.into())
                .text_size(t.text.sm)
                .text_color(t.colors.text_muted)
                .child(Text::new(key).resolve()),
        )
        .when(foot == Foot::Failed, |d| {
            d.child(
                div().debug_selector(|| "forum-retry".into()).child(
                    Button::new(
                        "forum-retry",
                        ButtonKind::Secondary,
                        Text::new(Key::ForumRetry),
                    )
                    .small()
                    .on_click(move |_, cx| drop(me.update(cx, |v, cx| v.retry(cx)))),
                ),
            )
        })
        .into_any_element()
}
