//! What stands over the posts (UI-92), as the current client's forum header:
//! the guidelines, the order, the layout and New Post in a row, the guidelines
//! text while it is open, and the tags to filter by under them.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_client::types::{ForumSort, ForumTag};
use owncord_ui::components::Segments;
use owncord_ui::forum_tag::{clear_filter_chip, tag_filter_chip};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::{ForumChoices, ForumLayout, MAX_TAG_FILTERS};

use crate::choices::keep;
use crate::view::ForumView;

const SORTS: [(ForumSort, &str, Key); 2] = [
    (ForumSort::Activity, "activity", Key::ForumSortActivity),
    (ForumSort::Created, "created", Key::ForumSortCreated),
];

fn layout_label(layout: ForumLayout) -> Key {
    match layout {
        ForumLayout::Cards => Key::ForumCards,
        ForumLayout::List => Key::ForumList,
        ForumLayout::Reader => Key::ForumReader,
        ForumLayout::Feed => Key::ForumFeed,
    }
}

impl ForumView {
    pub(crate) fn bar(&self, choices: ForumChoices, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        div()
            .debug_selector(|| "forum-bar".into())
            .flex_none()
            .flex()
            .flex_col()
            .gap(t.space.s2)
            .px(t.space.s4)
            .py(px(10.))
            .border_b_1()
            .border_color(t.colors.border)
            .child(self.toolbar(choices, cx))
            .children(self.guidelines(choices, cx))
            .children(self.tag_bar(cx))
            .into_any_element()
    }

    fn toolbar(&self, choices: ForumChoices, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(t.space.s2)
            .children(self.guidelines_button(choices, cx))
            .child(self.sort_segments(cx))
            .child(
                div()
                    .max_w_full()
                    .pl(t.space.s2)
                    .border_l_1()
                    .border_color(t.colors.border)
                    .child(self.layout_segments(choices.layout)),
            )
            .child(div().flex_1())
            .children(self.new_post_button(cx))
            .into_any_element()
    }

    fn tag_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let board = self.board(cx).filter(|b| !b.tags.is_empty())?;
        let t = *Theme::of(cx);
        let picked = self.pages.tags().to_vec();
        let full = picked.len() >= MAX_TAG_FILTERS;
        let chips: Vec<AnyElement> = (board.tags.iter())
            .map(|tag| {
                let on = picked.contains(&tag.id);
                self.tag_chip(tag, on, full && !on, cx)
            })
            .collect();
        let clear = (!picked.is_empty()).then(|| {
            let label = Text::new(Key::ForumClearFilter).resolve();
            clear_filter_chip(&t, "forum-clear".into(), label)
                .on_click(cx.listener(|v, _, _, cx| v.clear_tags(cx)))
        });
        Some(
            div()
                .id("forum-tags")
                .debug_selector(|| "forum-tags".into())
                .flex_none()
                // Many long tags in a narrow pane leave the posts their room.
                .max_h(px(120.))
                .overflow_y_scroll()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(t.space.s2)
                .children(chips)
                .children(clear)
                .into_any_element(),
        )
    }

    fn tag_chip(&self, tag: &ForumTag, on: bool, off: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = tag.id;
        let t = *Theme::of(cx);
        tag_filter_chip(&t, format!("forum-tag-{}", id.get()), tag, on, off)
            .when(!off, |d| {
                d.on_click(cx.listener(move |v, _, _, cx| v.toggle_tag(id, cx)))
            })
            .into_any_element()
    }

    fn new_post_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.may_post(cx) {
            return None;
        }
        let me = cx.entity().downgrade();
        let label = Text::new(Key::ForumNewPost);
        let button = Button::new("forum-new-post", ButtonKind::Primary, label)
            .leading_icon(IconName::Pencil)
            .on_click(move |window, cx| {
                drop(me.update(cx, |v, cx| v.write_post(window, cx)));
            });
        Some(
            div()
                .debug_selector(|| "forum-new-post".into())
                .child(button)
                .into_any_element(),
        )
    }

    /// The forum's topic, without the space around it.
    fn topic(&self, cx: &gpui::App) -> Option<SharedString> {
        let topic = self.channel(cx)?.topic.clone()?;
        let topic = topic.trim();
        (!topic.is_empty()).then(|| owncord_ui::streamer::written(topic, cx))
    }

    fn guidelines_button(
        &self,
        choices: ForumChoices,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.topic(cx)?;
        let actions = Rc::clone(&self.actions);
        let chevron = if choices.guidelines {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let label = Text::new(Key::ForumGuidelines);
        let button = Button::new("forum-guidelines", ButtonKind::Secondary, label)
            .leading_icon(chevron)
            .small()
            .on_click(move |_, _| {
                let open = SettingValue::Bool(!choices.guidelines);
                keep(&actions, registry::FORUM_GUIDELINES, open);
            });
        Some(
            div()
                .debug_selector(|| "forum-guidelines".into())
                .child(button)
                .into_any_element(),
        )
    }

    /// The topic under the toolbar, while it is open.
    fn guidelines(&self, choices: ForumChoices, cx: &mut Context<Self>) -> Option<AnyElement> {
        let topic = self.topic(cx).filter(|_| choices.guidelines)?;
        let t = *Theme::of(cx);
        Some(
            div()
                .id("forum-guidelines-text")
                .debug_selector(|| "forum-guidelines-text".into())
                .flex_none()
                .max_h(px(200.))
                .overflow_y_scroll()
                .px(t.space.s3)
                .py(px(6.))
                .rounded(t.radius.md)
                .border_1()
                .border_color(t.colors.border)
                .bg(t.colors.bg_secondary)
                .child(topic)
                .into_any_element(),
        )
    }

    fn sort_segments(&self, cx: &mut Context<Self>) -> AnyElement {
        let (now, me) = (self.pages.sort(), cx.entity().downgrade());
        let chosen = SORTS.iter().position(|(sort, ..)| *sort == now);
        let control = SORTS.iter().fold(
            Segments::new("forum-sort", chosen.unwrap_or_default()),
            |control, (_, suffix, key)| control.segment(*suffix, Text::new(*key).resolve()),
        );
        div()
            .debug_selector(|| "forum-sort".into())
            .child(control.on_pick(move |i, _, cx| {
                if let Some(&(sort, ..)) = SORTS.get(i) {
                    drop(me.update(cx, |v, cx| v.set_sort(sort, cx)));
                }
            }))
            .into_any_element()
    }

    fn layout_segments(&self, now: ForumLayout) -> AnyElement {
        let actions = Rc::clone(&self.actions);
        let chosen = ForumLayout::ALL.iter().position(|layout| *layout == now);
        let control = ForumLayout::ALL.iter().fold(
            Segments::new("forum", chosen.unwrap_or_default()),
            |control, layout| {
                let label = Text::new(layout_label(*layout)).resolve();
                control.segment(layout.id(), label)
            },
        );
        control
            .on_pick(move |i, _, _| {
                if let Some(layout) = ForumLayout::ALL.get(i) {
                    let layout = SettingValue::Text(layout.id().into());
                    keep(&actions, registry::FORUM_LAYOUT, layout);
                }
            })
            .into_any_element()
    }
}
