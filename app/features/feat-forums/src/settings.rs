//! The settings of a forum (UI-94): its tags, whether a post needs one, and
//! when a quiet post is archived. A part of Edit Channel, with a Save of its
//! own. What another manager changes meanwhile is merged into what is
//! written here (`ForumEditor`).
//!
//! The parts and the words are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/forums/ForumSettingsSection.ts`.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::forums::{ForumSettingsError, MAX_FORUM_TAGS, MAX_TAG_NAME_CHARS};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::dialog::{error_line, help};
use owncord_ui::kit::{IconName, Toggle};
use owncord_ui::{Button, ButtonKind, FieldEvent, Key, MenuItem, Text, TextField, Theme, UserText};
use owncord_viewmodel::{ForumEditor, ForumProblem, TagDraft, TagKey, ViewModels};

use crate::ForumActions;

/// The times the server takes, with their labels.
const ARCHIVE_TIMES: [(u32, Key); 4] = [
    (60, Key::ThreadHideHour),
    (1440, Key::ThreadHideDay),
    (4320, Key::ThreadHideDays),
    (10080, Key::ThreadHideWeek),
];

/// The two fields of a tag.
struct Row {
    key: TagKey,
    emoji: TextField,
    name: TextField,
    _changes: [Subscription; 2],
}

/// What stands over Save.
enum Line {
    Good(Key),
    Bad(Text),
}

/// The part of Edit Channel for a forum.
pub struct ForumSettingsView {
    models: Entity<ViewModels>,
    actions: Rc<dyn ForumActions>,
    session: SessionId,
    forum: ChannelId,
    editor: ForumEditor,
    rows: Vec<Row>,
    /// Takes the keyboard from a field that goes with its tag, so Escape
    /// still reaches the dialog around this part.
    focus: FocusHandle,
    line: Option<Line>,
    saving: bool,
    /// The changes made here so far.
    edits: u64,
    _tree: Subscription,
}

impl std::fmt::Debug for ForumSettingsView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForumSettingsView")
            .field("forum", &self.forum)
            .field("saving", &self.saving)
            .finish_non_exhaustive()
    }
}

fn problem_text(problem: ForumProblem) -> Text {
    match problem {
        ForumProblem::Name(_) => {
            Text::new(Key::ForumTagNameWrong).arg("max", MAX_TAG_NAME_CHARS.to_string())
        }
        ForumProblem::Twice(_) => Text::new(Key::ForumTagTwice),
        ForumProblem::Emoji(_) => Text::new(Key::ForumTagEmojiWrong),
        ForumProblem::TooMany => {
            Text::new(Key::ForumTagsTooMany).arg("max", MAX_FORUM_TAGS.to_string())
        }
        ForumProblem::NothingToPick => Text::new(Key::ForumTagsNone),
    }
}

fn why(e: ForumSettingsError) -> Key {
    match e {
        ForumSettingsError::Forbidden => Key::ForumSettingsForbidden,
        ForumSettingsError::Gone => Key::ForumPostGone,
        ForumSettingsError::Invalid => Key::ForumSettingsRefused,
        ForumSettingsError::RateLimited => Key::ForumPostRateLimited,
        ForumSettingsError::Unconfirmed => Key::ForumSettingsUnconfirmed,
        _ => Key::ForumSettingsFailed,
    }
}

impl ForumSettingsView {
    /// The settings of `forum`; `None` when that is no forum the user sees.
    pub fn open(
        models: &Entity<ViewModels>,
        actions: Rc<dyn ForumActions>,
        (session, forum): (SessionId, ChannelId),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let tree = models.read(cx).shown_tree().clone();
        let board = {
            let t = tree.read(cx);
            let here = t.session() == Some(session);
            t.channel(forum).filter(|_| here)?.forum.clone()?
        };
        let models = models.clone();
        Some(cx.new(|cx| {
            let mut view = Self {
                models,
                actions,
                session,
                forum,
                editor: ForumEditor::new(&board),
                rows: Vec::new(),
                focus: cx.focus_handle(),
                line: None,
                saving: false,
                edits: 0,
                _tree: cx.observe_in(&tree, window, |v: &mut Self, _, window, cx| {
                    v.sync(window, cx);
                }),
            };
            view.write_rows(window, cx);
            view
        }))
    }

    /// `None` with everything saved, else a number that is another one after
    /// every change.
    pub fn unsaved(&self) -> Option<u64> {
        self.editor.is_unsaved().then_some(self.edits)
    }

    /// Takes what the server says of the forum now.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tree = self.models.read(cx).shown_tree().read(cx);
        if tree.session() != Some(self.session) {
            return;
        }
        let Some(board) = tree.channel(self.forum).and_then(|c| c.forum.clone()) else {
            return;
        };
        if self.editor.changed(&board) {
            self.line = Some(Line::Good(Key::ForumSettingsMerged));
        }
        self.write_rows(window, cx);
        cx.notify();
    }

    /// Fields for the tags of the editor, with its texts.
    fn write_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut old = std::mem::take(&mut self.rows);
        let tags = self.editor.tags().to_vec();
        for tag in tags {
            let at = old.iter().position(|r| r.key == tag.key);
            let row = match at {
                Some(at) => old.swap_remove(at),
                None => Self::new_row(tag.key, window, cx),
            };
            for (field, text) in [(&row.name, &tag.name), (&row.emoji, &tag.emoji)] {
                if field.value(cx) != text.as_str() {
                    field.set_value(text.clone(), window, cx);
                }
            }
            self.rows.push(row);
        }
        let gone = |r: &Row| r.emoji.is_focused(window, cx) || r.name.is_focused(window, cx);
        if old.iter().any(gone) {
            window.focus(&self.focus, cx);
        }
    }

    fn new_row(key: TagKey, window: &mut Window, cx: &mut Context<Self>) -> Row {
        let emoji = TextField::new(Text::new(Key::ForumTagEmoji), false, window, cx);
        let name = TextField::new(Text::new(Key::ForumTagName), false, window, cx);
        let changes = [
            emoji.subscribe(window, cx, move |v: &mut Self, ev, window, cx| {
                v.typed(key, ev, window, cx);
            }),
            name.subscribe(window, cx, move |v: &mut Self, ev, window, cx| {
                v.typed(key, ev, window, cx);
            }),
        ];
        Row {
            key,
            emoji,
            name,
            _changes: changes,
        }
    }

    fn typed(&mut self, key: TagKey, ev: FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev == FieldEvent::Submit {
            self.save(window, cx);
            return;
        }
        let Some(row) = self.rows.iter().find(|r| r.key == key) else {
            return;
        };
        let (name, emoji) = (row.name.value(cx), row.emoji.value(cx));
        let named = self.editor.set_name(key, &name);
        // A text put in by `write_rows` is no change.
        if self.editor.set_emoji(key, &emoji) || named {
            self.edited(cx);
        }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.line = None;
        self.edits += 1;
        cx.notify();
    }

    fn change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut ForumEditor),
    ) {
        f(&mut self.editor);
        self.write_rows(window, cx);
        self.edited(cx);
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(window, cx, |e| {
            e.add();
        });
        if let Some(row) = self.rows.last() {
            row.name.focus(window, cx);
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let settings = match self.editor.save() {
            Ok(settings) => settings,
            Err(problem) => {
                let (row, emoji) = match problem {
                    ForumProblem::Name(k) | ForumProblem::Twice(k) => (Some(k), false),
                    ForumProblem::Emoji(k) => (Some(k), true),
                    ForumProblem::TooMany | ForumProblem::NothingToPick => (None, false),
                };
                if let Some(row) = self.rows.iter().find(|r| Some(r.key) == row) {
                    let field = if emoji { &row.emoji } else { &row.name };
                    field.focus(window, cx);
                }
                self.line = Some(Line::Bad(problem_text(problem)));
                cx.notify();
                return;
            }
        };
        self.saving = true;
        self.line = None;
        let answer = (self.actions).save_settings(self.session, self.forum, settings, cx);
        cx.spawn(async move |me, cx| {
            let answer = answer.await;
            me.update(cx, |v, cx| {
                v.saving = false;
                v.line = Some(match answer {
                    Ok(()) => {
                        v.editor.accepted();
                        Line::Good(Key::ForumSettingsSaved)
                    }
                    Err(e) => {
                        // One without an answer may still come as a change.
                        if e != ForumSettingsError::Unconfirmed {
                            v.editor.refused();
                        }
                        Line::Bad(Text::new(why(e)))
                    }
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn row(&self, at: usize, tag: &TagDraft, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let key = tag.key;
        let id = |part: &str| SharedString::from(format!("forum-tag-{part}-{at}"));
        let name = match tag.name.trim() {
            "" => Text::new(Key::ForumTagUnnamed).resolve(),
            name => UserText::new(name.to_owned()).0,
        };
        let button = |part: &str, glyph, label: Key, off: bool, f: fn(&mut ForumEditor, TagKey)| {
            let me = cx.entity().downgrade();
            let selector = id(part);
            let label = Text::new(label).arg("name", name.clone());
            div()
                .flex_none()
                .debug_selector(move || selector.to_string())
                .child(
                    Button::icon(id(part), glyph, label)
                        .small()
                        .disabled(off)
                        .on_click(move |window, cx| {
                            drop(me.update(cx, |v, cx| v.change(window, cx, |e| f(e, key))));
                        }),
                )
        };
        let last = at + 1 == self.rows.len();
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
            .child(button(
                "up",
                IconName::ChevronUp,
                Key::ForumTagUp,
                at == 0,
                |e, k| e.shift(k, true),
            ))
            .child(button(
                "down",
                IconName::ChevronDown,
                Key::ForumTagDown,
                last,
                |e, k| e.shift(k, false),
            ))
            .child(button(
                "remove",
                IconName::Trash,
                Key::ForumTagRemove,
                false,
                ForumEditor::remove,
            ))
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
