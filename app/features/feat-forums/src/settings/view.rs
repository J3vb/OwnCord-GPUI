//! The forum's settings drawn: the tags, the two rules and Save.

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::forums::MAX_FORUM_TAGS;
use owncord_ui::dialog::{error_line, help};
use owncord_ui::kit::{IconName, Toggle};
use owncord_ui::{Button, ButtonKind, Key, MenuItem, Text, Theme, UserText};
use owncord_viewmodel::TagDraft;

use super::{ForumSettingsView, Line, Row};

/// The times the server takes, with their labels.
const ARCHIVE_TIMES: [(u32, Key); 4] = [
    (60, Key::ThreadHideHour),
    (1440, Key::ThreadHideDay),
    (4320, Key::ThreadHideDays),
    (10080, Key::ThreadHideWeek),
];

impl ForumSettingsView {
    fn row(&self, at: usize, tag: &TagDraft, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let key = tag.key;
        let id = |part: &str| SharedString::from(format!("forum-tag-{part}-{at}"));
        let name = match tag.name.trim() {
            "" => Text::new(Key::ForumTagUnnamed).resolve(),
            name => UserText::new(name.to_owned()).0,
        };
        let label = |label: Key| Text::new(label).arg("name", name.clone());
        let shown = |part: &str, button: Button| {
            let selector = id(part);
            div()
                .flex_none()
                .debug_selector(move || selector.to_string())
                .child(button)
        };
        let shift = |up: bool| {
            let me = cx.entity().downgrade();
            let (part, glyph, words, focus, off) = if up {
                let off = at == 0;
                ("up", IconName::ChevronUp, Key::ForumTagUp, &row.up, off)
            } else {
                let off = at + 1 == self.rows.len();
                (
                    "down",
                    IconName::ChevronDown,
                    Key::ForumTagDown,
                    &row.down,
                    off,
                )
            };
            // Of the tag, not of its place.
            let id = SharedString::from(format!("forum-tag-{part}-of-{}", key.get()));
            let button = Button::icon(id, glyph, label(words))
                .small()
                .disabled(off)
                .track_focus(focus)
                .on_click(move |window, cx| {
                    drop(me.update(cx, |v, cx| v.shift(key, up, window, cx)));
                });
            shown(part, button)
        };
        let me = cx.entity().downgrade();
        let remove = Button::icon(id("remove"), IconName::Trash, label(Key::ForumTagRemove))
            .small()
            .on_click(move |window, cx| {
                drop(me.update(cx, |v, cx| v.change(window, cx, |e| e.remove(key))));
            });
        let (emoji_id, name_id) = (id("emoji"), id("name"));
        div()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .child(
                div()
                    .flex_none()
                    .w(px(96.))
                    .debug_selector({
                        let id = emoji_id.clone();
                        move || id.to_string()
                    })
                    .child(row.emoji.render(emoji_id.into())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .debug_selector({
                        let id = name_id.clone();
                        move || id.to_string()
                    })
                    .child(row.name.render(name_id.into())),
            )
            .child(shift(true))
            .child(shift(false))
            .child(shown("remove", remove))
            .into_any_element()
    }

    fn tags(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let tags = self.editor.tags();
        let rows: Vec<AnyElement> = (tags.iter().zip(&self.rows).enumerate())
            .map(|(at, (tag, row))| self.row(at, tag, row, cx))
            .collect();
        let me = cx.entity().downgrade();
        let count = Text::new(Key::ForumTagsCount)
            .arg("count", tags.len().to_string())
            .arg("max", MAX_FORUM_TAGS.to_string());
        div()
            .flex()
            .flex_col()
            .gap(t.space.s2)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(t.text.sm)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(Text::new(Key::ForumPostTags).resolve()),
                    )
                    .child(
                        div()
                            .debug_selector(|| "forum-tags-count".into())
                            .text_color(t.colors.text_muted)
                            .child(count.resolve()),
                    ),
            )
            .when(rows.is_empty(), |d| {
                d.child(help(&t, Text::new(Key::ForumTagsEmpty)).mb(px(0.)))
            })
            .children(rows)
            .child(
                div().flex().child(
                    div().debug_selector(|| "forum-tag-add".into()).child(
                        Button::new(
                            "forum-tag-add",
                            ButtonKind::Secondary,
                            Text::new(Key::ForumTagAdd),
                        )
                        .leading_icon(IconName::Plus)
                        .small()
                        .disabled(!self.editor.can_add())
                        .on_click(move |window, cx| {
                            drop(me.update(cx, |v, cx| v.add(window, cx)));
                        }),
                    ),
                ),
            )
            .child(help(&t, Text::new(Key::ForumTagsHint)).mb(px(0.)))
            .into_any_element()
    }

    fn archive_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let (now, me) = (self.editor.auto_archive(), cx.entity().downgrade());
        let shown = ARCHIVE_TIMES.iter().find(|(m, _)| *m == now);
        let label = shown.map_or(Key::ThreadHideDay, |(_, key)| *key);
        div()
            .flex_none()
            .debug_selector(|| "forum-archive".into())
            .child(
                Button::new("forum-archive", ButtonKind::Secondary, Text::new(label))
                    .caret()
                    .with_menu_from(move |_| {
                        let item = |(minutes, key): (u32, Key)| {
                            let me = me.clone();
                            MenuItem::new(Text::new(key), move |window, cx| {
                                drop(me.update(cx, |v, cx| {
                                    v.change(window, cx, |e| e.set_auto_archive(minutes));
                                }));
                            })
                            .picked(minutes == now)
                        };
                        ARCHIVE_TIMES.into_iter().map(item).collect()
                    }),
            )
            .into_any_element()
    }
}

/// A rule: what it is and does on the left, its control on the right.
fn rule(title: Key, hint: Key, control: AnyElement, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    div()
        .flex()
        .items_center()
        .gap(t.space.s4)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(Text::new(title).resolve()),
                )
                .child(help(&t, Text::new(hint)).mb(px(0.))),
        )
        .child(control)
        .into_any_element()
}

impl Render for ForumSettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (toggled, saved) = (cx.entity().downgrade(), cx.entity().downgrade());
        let require = Toggle::new("forum-require-tag", self.editor.require_tag()).on_change(
            move |on, window, cx| {
                drop(toggled.update(cx, |v, cx| v.change(window, cx, |e| e.set_require_tag(on))));
            },
        );
        let require = div()
            .flex_none()
            .debug_selector(|| "forum-require-tag".into())
            .child(require)
            .into_any_element();
        let archive = self.archive_button(cx);
        let save = if self.saving {
            Key::ForumSettingsSaving
        } else {
            Key::ForumSettingsSave
        };
        let line = self.line.as_ref().map(|line| match line {
            Line::Good(key) => help(&t, Text::new(*key))
                .debug_selector(|| "forum-settings-note".into())
                .mb(px(0.)),
            Line::Bad(text) => error_line(&t, "forum-settings-error", text.clone()).mt(px(0.)),
        });
        div()
            .debug_selector(|| "forum-settings".into())
            .track_focus(&self.focus)
            .w_full()
            .flex()
            .flex_col()
            .gap(t.space.s5)
            .child(self.tags(cx))
            .child(rule(
                Key::ForumTagRequire,
                Key::ForumTagRequireHint,
                require,
                cx,
            ))
            .child(rule(Key::ForumArchive, Key::ForumArchiveHint, archive, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(t.space.s3)
                    .child(div().flex_1().min_w_0().children(line))
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(|| "forum-settings-save".into())
                            .child(
                                Button::new(
                                    "forum-settings-save",
                                    ButtonKind::Primary,
                                    Text::new(save),
                                )
                                .disabled(self.saving)
                                .on_click(move |window, cx| {
                                    drop(saved.update(cx, |v, cx| v.save(window, cx)));
                                }),
                            ),
                    ),
            )
    }
}
