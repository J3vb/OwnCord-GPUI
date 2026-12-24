//! One row drawn: a post in each layout, the older posts' heading and the
//! last row.

use gpui::{
    AnyElement, Div, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, WeakEntity, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::ChannelId;
use owncord_ui::forum_tag::tag_mark;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Avatar, Button, ButtonKind, Key, Text, play_on_hover};

use super::{BY, DOT, Foot, LAST, REPLIES, Shape, cell};
use crate::post::PostText;
use crate::view::ForumView;

/// The id of a post's element.
pub(super) fn name(id: ChannelId) -> (&'static str, u64) {
    ("forum-post", id.get().unsigned_abs())
}

/// A post one can press, drawn in `row`.
pub(super) fn press(
    row: Stateful<Div>,
    post: &PostText,
    current: bool,
    shape: Shape,
    me: &WeakEntity<ForumView>,
    t: &ThemeTokens,
) -> Stateful<Div> {
    let c = t.colors;
    let (id, me) = (post.id, me.clone());
    let block = matches!(shape, Shape::Cards(_) | Shape::Feed);
    let row = row
        .debug_selector(move || format!("forum-post-{id}"))
        .cursor_pointer()
        .border_1()
        .border_color(gpui::transparent_black())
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

pub(super) fn older(t: &ThemeTokens) -> AnyElement {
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

pub(super) fn foot_row(foot: Foot, me: &WeakEntity<ForumView>, t: &ThemeTokens) -> AnyElement {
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
