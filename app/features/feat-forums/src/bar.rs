//! The bar over the posts (UI-92): the tags to filter by on the left; the
//! guidelines, the order, the layout and New Post on the right. In a narrow pane the
//! right half goes under the tags, and the tags that do not fit in a menu.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_client::types::{ForumSort, ForumTag, TagId};
use owncord_ui::forum_tag::{TAG_CHIP_HEIGHT, tag_chip, tag_label};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Button, ButtonKind, Key, MenuItem, Text, Theme, UserText};
use owncord_viewmodel::{ForumChoices, ForumLayout, MAX_TAG_FILTERS};

use crate::choices::keep;
use crate::view::ForumView;

/// Under this width only the first tags are chips.
const NARROW: f32 = 520.;
/// Under this one New Post is its icon.
const TIGHT: f32 = 360.;
/// How many tags stay in a narrow pane.
const NARROW_TAGS: usize = 3;
const TIGHT_TAGS: usize = 2;

fn layout_button(layout: ForumLayout) -> (IconName, Key, &'static str) {
    match layout {
        ForumLayout::Cards => (IconName::LayoutGrid, Key::ForumCards, "forum-cards"),
        ForumLayout::List => (IconName::List, Key::ForumList, "forum-list"),
        ForumLayout::Reader => (IconName::Columns2, Key::ForumReader, "forum-reader"),
        ForumLayout::Feed => (IconName::GalleryVertical, Key::ForumFeed, "forum-feed"),
    }
}

impl ForumView {
    pub(crate) fn bar(
        &self,
        choices: ForumChoices,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let tags = self.tag_chips(width, cx);
        let under = |limit| width > px(0.) && width < px(limit);
        let narrow = under(NARROW);
        div()
            .debug_selector(|| "forum-bar".into())
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(t.space.s2)
            .px(t.space.s3)
            .py(t.space.s2)
            .border_b_1()
            .border_color(t.colors.border)
            .children(tags)
            .child(
                div()
                    .ml_auto()
                    .max_w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(t.space.s2)
                    .children(self.guidelines_button(choices, narrow, cx))
                    .child(self.sort_button(narrow, cx))
                    .child(self.layout_buttons(choices.layout, cx))
                    .children(self.new_post_button(under(TIGHT), cx)),
            )
            .into_any_element()
    }

    fn tag_chips(&self, width: Pixels, cx: &mut Context<Self>) -> Option<AnyElement> {
        let board = self.board(cx).filter(|b| !b.tags.is_empty())?;
        let t = *Theme::of(cx);
        let picked = self.pages.tags().to_vec();
        let full = picked.len() >= MAX_TAG_FILTERS;
        let stay = if width < px(TIGHT) {
            TIGHT_TAGS
        } else {
            NARROW_TAGS
        };
        let narrow = width > px(0.) && width < px(NARROW) && board.tags.len() > stay + 1;
        // One that is on stays in sight.
        let (chips, rest): (Vec<_>, Vec<_>) = (board.tags.iter().enumerate())
            .partition(|(i, tag)| !narrow || *i < stay || picked.contains(&tag.id));
        let chips: Vec<AnyElement> = (chips.into_iter())
            .map(|(_, tag)| {
                let on = picked.contains(&tag.id);
                self.tag_chip(tag, on, full && !on, cx)
            })
            .collect();
        let rest = (!rest.is_empty()).then(|| {
            let me = cx.entity().downgrade();
            let items: Rc<[(TagId, SharedString)]> = (rest.iter())
                .map(|(_, tag)| (tag.id, tag_label(tag)))
                .collect();
            div().debug_selector(|| "forum-more-tags".into()).child(
                Button::new(
                    "forum-more-tags",
                    ButtonKind::Secondary,
                    Text::new(Key::ForumMoreTags).arg("n", rest.len().to_string()),
                )
                .small()
                .with_menu_from(move |_| {
                    (items.iter())
                        .map(|(id, label)| {
                            let (me, id) = (me.clone(), *id);
                            MenuItem::user(UserText::new(label.clone()), move |_, cx| {
                                drop(me.update(cx, |v, cx| v.toggle_tag(id, cx)));
                            })
                            .disabled(full)
                        })
                        .collect()
                }),
            )
        });
        let me = cx.entity().downgrade();
        let clear = (!picked.is_empty()).then(|| {
            div().debug_selector(|| "forum-clear".into()).child(
                Button::new(
                    "forum-clear",
                    ButtonKind::Ghost,
                    Text::new(Key::ForumClearFilter),
                )
                .small()
                .on_click(move |_, cx| drop(me.update(cx, |v, cx| v.clear_tags(cx)))),
            )
        });
        Some(
            div()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(t.space.s2)
                .children(chips)
                .children(rest)
                .children(clear)
                .into_any_element(),
        )
    }

    fn tag_chip(&self, tag: &ForumTag, on: bool, off: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = tag.id;
        let t = *Theme::of(cx);
        tag_chip(&t, format!("forum-tag-{}", id.get()), tag, on, off)
            .when(!off, |d| {
                d.on_click(cx.listener(move |v, _, _, cx| v.toggle_tag(id, cx)))
            })
            .into_any_element()
    }

    fn new_post_button(&self, tight: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.may_post(cx) {
            return None;
        }
        let me = cx.entity().downgrade();
        let c = Theme::of(cx).colors;
        let label = Text::new(Key::ForumNewPost);
        let button = if tight {
            Button::icon("forum-new-post", IconName::Pencil, label)
        } else {
            Button::new("forum-new-post", ButtonKind::Primary, label).leading_icon(IconName::Pencil)
        };
        let button = button.small().on_click(move |window, cx| {
            drop(me.update(cx, |v, cx| v.write_post(window, cx)));
        });
        Some(
            div()
                .debug_selector(|| "forum-new-post".into())
                .when(tight, |d| {
                    d.rounded(Theme::of(cx).radius.sm)
                        .bg(c.accent)
                        .text_color(c.on_accent)
                })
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
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.topic(cx)?;
        let actions = Rc::clone(&self.actions);
        let label = Text::new(Key::ForumGuidelines);
        let button = if narrow {
            Button::icon("forum-guidelines", IconName::Info, label)
        } else {
            Button::new("forum-guidelines", ButtonKind::Secondary, label)
                .leading_icon(IconName::Info)
        }
        .small()
        .selected(choices.guidelines)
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

    /// The topic under the bar, while it is open.
    pub(crate) fn guidelines(
        &self,
        choices: ForumChoices,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let topic = self.topic(cx).filter(|_| choices.guidelines)?;
        let t = *Theme::of(cx);
        Some(
            div()
                .id("forum-guidelines-text")
                .debug_selector(|| "forum-guidelines-text".into())
                .flex_none()
                .max_h(px(200.))
                .overflow_y_scroll()
                .px(t.space.s4)
                .py(t.space.s3)
                .bg(t.colors.bg_secondary)
                .border_b_1()
                .border_color(t.colors.border)
                .child(topic)
                .into_any_element(),
        )
    }

    fn sort_button(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let label = |sort| match sort {
            ForumSort::Activity => Key::ForumSortActivity,
            ForumSort::Created => Key::ForumSortCreated,
        };
        let (now, me) = (self.pages.sort(), cx.entity().downgrade());
        let shown = match now {
            ForumSort::Activity if narrow => Key::ForumSortActivityShort,
            _ => label(now),
        };
        div()
            .id("forum-sort-tip")
            .debug_selector(|| "forum-sort".into())
            .tooltip(tooltip(Text::new(Key::ForumSortLabel).resolve()))
            .child(
                Button::new("forum-sort", ButtonKind::Secondary, Text::new(shown))
                    .caret()
                    .small()
                    .with_menu_from(move |_| {
                        [ForumSort::Activity, ForumSort::Created]
                            .into_iter()
                            .map(|sort| {
                                let me = me.clone();
                                MenuItem::new(Text::new(label(sort)), move |_, cx| {
                                    drop(me.update(cx, |v, cx| v.set_sort(sort, cx)));
                                })
                                .picked(sort == now)
                            })
                            .collect()
                    }),
            )
            .into_any_element()
    }

    fn layout_buttons(&self, now: ForumLayout, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        div()
            .flex()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border_control)
            .overflow_hidden()
            .children(ForumLayout::ALL.map(|layout| {
                let (glyph, label, name) = layout_button(layout);
                let (on, actions) = (layout == now, Rc::clone(&self.actions));
                div()
                    .id(name)
                    .debug_selector(move || name.into())
                    .h(px(TAG_CHIP_HEIGHT - 2.))
                    .w(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .focusable()
                    .tab_index(0)
                    .focus_visible(move |s| s.bg(c.bg_hover).text_color(c.focus_ring))
                    .tooltip(tooltip(Text::new(label).resolve()))
                    .map(|d| {
                        if on {
                            d.bg(c.bg_active).text_color(c.header_primary)
                        } else {
                            d.text_color(c.text_muted).hover(move |s| s.bg(c.bg_hover))
                        }
                    })
                    .on_click(move |_, _, _| {
                        let layout = SettingValue::Text(layout.id().into());
                        keep(&actions, registry::FORUM_LAYOUT, layout);
                    })
                    .child(icon(glyph).size(px(15.)))
            }))
            .into_any_element()
    }
}
