//! What stands under the posts: the next page's line, and how many posts are
//! left out (UI-190).

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Button, ButtonKind, Key, LeftOut, Text, Theme, left_out};

use crate::rows::{FEED, Foot, Shape};
use crate::view::ForumView;

pub(crate) fn left_out_row(
    count: usize,
    shape: Shape,
    me: &WeakEntity<ForumView>,
    cx: &App,
) -> AnyElement {
    let me = me.clone();
    let show = move |_: &mut Window, cx: &mut App| {
        drop(me.update(cx, ForumView::show_blocked));
    };
    div()
        .when(shape == Shape::Feed, |d| {
            d.w_full().max_w(px(FEED)).mx_auto()
        })
        .p(Theme::of(cx).space.s3)
        .children(left_out(LeftOut::Posts, count, show, cx))
        .into_any_element()
}

pub(crate) fn foot_row(foot: Foot, me: &WeakEntity<ForumView>, t: &ThemeTokens) -> AnyElement {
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
