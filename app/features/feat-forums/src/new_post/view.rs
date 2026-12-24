//! The New Post window drawn: the guidelines, the fields, the tags and the
//! foot with its buttons.

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ForumTag, MAX_MESSAGE_CHARS, MAX_POST_TAGS, MAX_THREAD_NAME_CHARS};
use owncord_ui::dialog::error_line;
use owncord_ui::forum_tag::tag_chip;
use owncord_ui::kit::Pasting;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};

use super::NewPostDialog;

const WIDTH: f32 = 540.;
/// What the window leaves free above and below, with its own head and foot.
const AROUND: f32 = 200.;

impl NewPostDialog {
    fn guidelines(&self, cx: &App) -> Option<AnyElement> {
        let topic = self.channel(cx)?.topic.clone()?;
        let topic = topic.trim();
        if topic.is_empty() {
            return None;
        }
        let t = *Theme::of(cx);
        Some(
            div()
                .debug_selector(|| "new-post-guidelines".into())
                .px(t.space.s3)
                .py(t.space.s2)
                .rounded(t.radius.sm)
                .bg(t.colors.bg_tertiary)
                .text_size(t.text.sm)
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.colors.header_primary)
                        .child(Text::new(Key::ForumGuidelines).resolve()),
                )
                .child(owncord_ui::streamer::written(topic, cx))
                .into_any_element(),
        )
    }

    /// The name over a field, with a note on the right.
    fn head(name: Key, note: Text, over: bool, cx: &App) -> gpui::Div {
        let t = *Theme::of(cx);
        div()
            .mb(t.space.s1)
            .flex()
            .items_end()
            .justify_between()
            .text_size(t.text.sm)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.header_primary)
                    .child(Text::new(name).resolve()),
            )
            .child(
                div()
                    .text_color(if over {
                        t.colors.text_danger
                    } else {
                        t.colors.text_muted
                    })
                    .child(note.resolve()),
            )
    }

    fn counted(name: Key, count: usize, max: usize, cx: &App) -> gpui::Div {
        let note = Text::new(Key::ForumPostCount)
            .arg("count", count.to_string())
            .arg("max", max.to_string());
        Self::head(name, note, count > max, cx)
    }

    fn tag_part(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let board = (self.channel(cx)?.forum.clone()).filter(|b| !b.tags.is_empty())?;
        let t = *Theme::of(cx);
        let note = if board.require_tag {
            Text::new(Key::ForumPostTagsRequired)
        } else {
            Text::new(Key::ForumPostTagsOptional).arg("max", MAX_POST_TAGS.to_string())
        };
        let picked = self.picked(cx);
        let full = picked.len() >= MAX_POST_TAGS;
        let chips: Vec<AnyElement> = (board.tags.iter().enumerate())
            .map(|(at, tag): (usize, &ForumTag)| {
                let (id, on) = (tag.id, picked.contains(&tag.id));
                let name = format!("new-post-tag-{}", id.get());
                let off = full && !on;
                tag_chip(&t, name, tag, on, off)
                    .when(at == 0, |d| d.track_focus(&self.first_tag))
                    .when(!off, |d| {
                        d.on_click(cx.listener(move |d, _, _, cx| d.toggle(id, cx)))
                    })
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .child(Self::head(Key::ForumPostTags, note, false, cx))
                .child(div().flex().flex_wrap().gap(t.space.s2).children(chips))
                .into_any_element(),
        )
    }

    fn foot(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let (cancel, post) = (cx.entity().downgrade(), cx.entity().downgrade());
        let submit = if self.sending {
            Key::ForumPostSending
        } else {
            Key::ForumPostSubmit
        };
        div()
            .flex_none()
            .px(t.space.s5)
            .py(t.space.s3)
            .border_t_1()
            .border_color(t.colors.border)
            .children((self.error.clone()).map(|(_, text)| {
                error_line(&t, "new-post-error", text)
                    .mt(px(0.))
                    .mb(t.space.s3)
            }))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(t.space.s2)
                    .child(
                        div().debug_selector(|| "new-post-cancel".into()).child(
                            Button::new(
                                "new-post-cancel",
                                ButtonKind::Secondary,
                                Text::new(Key::Cancel),
                            )
                            .disabled(self.sending)
                            .on_click(move |_, cx| drop(cancel.update(cx, |d, cx| d.close(cx)))),
                        ),
                    )
                    .child(
                        div().debug_selector(|| "new-post-submit".into()).child(
                            Button::new("new-post-submit", ButtonKind::Primary, Text::new(submit))
                                .disabled(self.sending)
                                .loading(self.sending)
                                .on_click(move |window, cx| {
                                    drop(post.update(cx, |d, cx| d.submit(window, cx)));
                                }),
                        ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for NewPostDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let count = |text: SharedString| text.trim().chars().count();
        let titled = count(self.title.value(cx));
        let written = count(self.message.value(cx));
        let me = cx.entity().downgrade();
        let room = window.viewport_size().height - px(AROUND);
        let body = div()
            .id("new-post-body")
            .max_h(room.max(px(160.)))
            .overflow_y_scroll()
            .p(t.space.s5)
            .flex()
            .flex_col()
            .gap(t.space.s4)
            .children(self.guidelines(cx))
            .child(
                div()
                    .debug_selector(|| "new-post-title".into())
                    .child(Self::counted(
                        Key::ForumPostTitle,
                        titled,
                        MAX_THREAD_NAME_CHARS,
                        cx,
                    ))
                    .child(self.title.render("new-post-title".into())),
            )
            .children(self.tag_part(cx))
            .child(
                div()
                    .debug_selector(|| "new-post-message".into())
                    .child(Self::counted(
                        Key::ForumPostMessage,
                        written,
                        MAX_MESSAGE_CHARS,
                        cx,
                    ))
                    .child(self.message.render_area_with(
                        "new-post-message".into(),
                        move |pasting, _, cx| {
                            me.update(cx, |d, cx| match pasting {
                                Pasting::Here(item) => d.paste(item, cx),
                                Pasting::Coming(picture) => d.paste_coming(picture, cx),
                            })
                            .unwrap_or(false)
                        },
                    )),
            )
            .children(self.file_part(cx));
        div()
            .debug_selector(|| "new-post".into())
            .w(px(WIDTH))
            .max_w(window.viewport_size().width - px(24.))
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .bg(t.colors.bg_primary)
            .border_1()
            .border_color(t.colors.border)
            .shadow_lg()
            .child(
                div()
                    .flex_none()
                    .px(t.space.s5)
                    .py(t.space.s4)
                    .border_b_1()
                    .border_color(t.colors.border)
                    .text_size(t.text.lg)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    .child(Text::new(Key::ForumNewPost).resolve()),
            )
            .child(body)
            .child(self.foot(cx))
    }
}
