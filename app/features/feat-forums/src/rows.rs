//! The posts, in the layout the user chose (UI-92), as one virtual list.

mod shapes;

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ListState, ParentElement as _, Pixels, Stateful, Styled as _, WeakEntity, div, list,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, ThreadRow};
use owncord_ui::{Key, Stops, Text, Theme};
use owncord_viewmodel::{ForumFoot, ForumLayout, ForumPosts};

use self::shapes::{older, press};
use crate::foot::{foot_row, left_out_row};
use crate::post::PostText;
use crate::view::ForumView;

/// The narrowest card.
const CARD: f32 = 260.;
/// The widest block of the feed.
pub(crate) const FEED: f32 = 760.;
/// Under this width the table has no room for its columns.
const TABLE: f32 = 560.;
/// The columns of the table beside the post's own.
const DOT: f32 = 12.;
const BY: f32 = 140.;
const REPLIES: f32 = 72.;
const LAST: f32 = 104.;

/// How a row is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// Columns.
    Table,
    /// Three short lines, for a list too narrow for its columns.
    Lines,
    /// The same, beside the open post.
    Reader,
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
            ForumLayout::Reader => Self::Reader,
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
    /// How many posts of blocked people are left out (UI-190).
    LeftOut(usize),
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

/// The rows of `posts`, with the line for the `left_out` ones under them.
pub(crate) fn keys(
    posts: &ForumPosts,
    left_out: usize,
    shape: Shape,
    foot: ForumFoot,
) -> Vec<RowKey> {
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
    if left_out > 0 {
        keys.push(RowKey::LeftOut(left_out));
    }
    match foot {
        ForumFoot::Loading | ForumFoot::More => keys.push(RowKey::Foot(Foot::Loading)),
        ForumFoot::Failed => keys.push(RowKey::Foot(Foot::Failed)),
        ForumFoot::End => {}
    }
    keys
}

/// The posts the keyboard goes to, each with its row.
pub(crate) fn stops(keys: &[RowKey]) -> Stops<ChannelId> {
    let posts = |key: &RowKey| match key {
        RowKey::Post(id) => vec![*id],
        RowKey::Cards(ids) => ids.clone(),
        RowKey::Older | RowKey::LeftOut(_) | RowKey::Foot(_) => Vec::new(),
    };
    (keys.iter().enumerate())
        .flat_map(|(row, key)| posts(key).into_iter().map(move |id| (id, row)))
        .collect()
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
        .gap(t.space.s1)
        .px(t.space.s4)
        .py(px(48.))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.header_primary)
                .child(Text::new(title).resolve()),
        )
        .children((may_post && !filtered).then(|| {
            div()
                .debug_selector(|| "forum-empty-hint".into())
                .text_size(t.text.xs)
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
        .gap(t.space.s3)
        .min_h(px(32.))
        .mx(t.space.s4)
        .mt(t.space.s2)
        .px(t.space.s3)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_color(t.colors.border)
        .rounded_t(t.radius.sm)
        .bg(t.colors.bg_secondary)
        .text_size(t.text.xxs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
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
            &self.without(cx),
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
            let row = self.keyboard.row(id, div().id(shapes::name(*id)), cx);
            Some(press(row, &post, open == Some(*id), shape, me, &t))
        };
        match key {
            RowKey::Older => older(&t),
            RowKey::Foot(foot) => foot_row(*foot, me, &t),
            RowKey::LeftOut(count) => left_out_row(*count, shape, me, cx),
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
