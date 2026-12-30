//! One row drawn: a post in each layout, the older posts' heading and the
//! last row. The measures are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/styles/app/{forums,deck-forums}.css`.

use gpui::{
    AnyElement, Div, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, WeakEntity, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::ChannelId;
use owncord_ui::forum_tag::tag_mark;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Avatar, Key, Text, play_on_hover};

use super::{BY, DOT, LAST, REPLIES, Shape, cell};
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
            (true, _) => d.bg(c.bg_hover),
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
        Shape::Lines => compact_row(row, post, t)
            .px(t.space.s3)
            .children(news(post, t)),
        Shape::Reader => compact_row(row, post, t).px(t.space.s4),
        Shape::Cards(_) => card(row, post, t),
        Shape::Feed => feed_block(row, post, t),
    }
}

/// The title, a lock on a locked post, and its tags; `squared` as the
/// columns of the list draw them.
fn head(post: &PostText, size: Pixels, squared: bool, t: &ThemeTokens) -> Div {
    let c = t.colors;
    let tag = |label| {
        tag_mark(label, t).when(squared, |d| {
            d.rounded(t.radius.sm)
                .bg(c.bg_tertiary)
                .border_1()
                .border_color(c.border_strong)
        })
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.))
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
                    .children(post.tags.iter().cloned().map(tag)),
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
        .when(post.stand_in, |d| {
            d.italic().text_color(t.colors.text_muted)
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

/// The message sign and the number of replies.
fn stats(post: &PostText, t: &ThemeTokens) -> Div {
    let c = t.colors;
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(t.space.s1)
        .text_size(t.text.sm)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.text_muted)
        .child(
            icon(IconName::MessageSquare)
                .size(px(14.))
                .text_color(c.text_muted),
        )
        .child(post.replies.to_string())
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
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.text_normal)
            .child(text.resolve()),
    )
}

fn table_row(row: Stateful<Div>, post: &PostText, t: &ThemeTokens) -> Stateful<Div> {
    let c = t.colors;
    // Filled with something new, a ring when read, nothing on a post the
    // user does not follow.
    let dot = post.unread.map(|n| {
        div().size(px(8.)).rounded_full().map(|d| {
            if n > 0 {
                d.bg(c.header_primary)
            } else {
                d.border_1().border_color(c.border_strong)
            }
        })
    });
    row.flex()
        .items_center()
        .gap(t.space.s3)
        .px(t.space.s3)
        .py(t.space.s2)
        .min_h(px(56.))
        .child(
            div()
                .flex_none()
                .w(px(DOT))
                .flex()
                .justify_center()
                .children(dot),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(head(post, t.text.md, true, t))
                .child(preview(post, 1, t).text_color(c.text_muted)),
        )
        .child(
            cell(BY)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .child(Avatar::new(post.author.clone(), px(18.)).picture(post.picture.clone()))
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
                        .text_color(c.header_primary)
                        .child(post.replies.to_string()),
                )
                .children(news(post, t)),
        )
        .child(
            cell(LAST)
                .text_right()
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(post.last.clone()),
        )
}

/// The short row of the list beside the reader, and of a narrow list.
fn compact_row(row: Stateful<Div>, post: &PostText, t: &ThemeTokens) -> Stateful<Div> {
    row.flex()
        .items_start()
        .gap(t.space.s2)
        .py(t.space.s2)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(t.space.s1)
                .child(head(post, t.text.md, false, t))
                .child(preview(post, 1, t))
                .child(small(post.detail(), t)),
        )
        .child(stats(post, t))
}

fn card(row: Stateful<Div>, post: &PostText, t: &ThemeTokens) -> Stateful<Div> {
    row.flex()
        .flex_col()
        .gap(t.space.s3)
        .p(t.space.s3)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(t.space.s1)
                .child(head(post, t.text.lg, false, t))
                .child(preview(post, 3, t))
                .child(small(post.detail(), t)),
        )
        .child(
            div()
                .flex()
                .items_end()
                .justify_between()
                .child(Avatar::new(post.author.clone(), px(24.)).picture(post.picture.clone()))
                .child(stats(post, t)),
        )
}

fn feed_block(row: Stateful<Div>, post: &PostText, t: &ThemeTokens) -> Stateful<Div> {
    row.flex()
        .items_start()
        .gap(t.space.s3)
        .px(t.space.s4)
        .py(px(14.))
        .child(Avatar::new(post.author.clone(), px(36.)).picture(post.picture.clone()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(t.space.s1)
                .child(head(post, px(18.), false, t))
                .child(preview(post, 6, t))
                .child(small(post.detail(), t)),
        )
        .child(stats(post, t))
}

pub(super) fn older(t: &ThemeTokens) -> AnyElement {
    div()
        .debug_selector(|| "forum-older".into())
        .px(t.space.s3)
        .pt(t.space.s4)
        .pb(t.space.s1)
        .text_size(t.text.xs)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text_muted)
        .child(Text::new(Key::ForumOlder).resolve().to_uppercase())
        .into_any_element()
}
