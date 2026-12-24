//! Making a channel (UI-109): its type, name, topic and category beside the
//! channel list with the new row in place.
//!
//! The rules and the texts are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/channels/CreateChannelModal.ts` and
//! `createChannelPreview.ts`.

use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{CategoryId, ChannelKind, ChannelOp, NewChannel, SessionId};
use owncord_ui::components::{CategoryHeader, ChannelGlyph, ChannelRowView};
use owncord_ui::dialog::{buttons, close_later, error_line, present};
use owncord_ui::kit::{Button, ButtonKind, IconName, MenuItem};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{FieldEvent, Key, OverlayHost, Text, TextField, Theme, UserText};
use owncord_viewmodel::{ChannelDraft, ChannelGroup, ChannelTree, GroupKey, Right, ViewModels};

use super::channel_fields::{MAX_NAME_CHARS, label};
use super::channel_menu::MenuSource;
use super::panels::glyph;
use super::refused::{channel_change, close_without, keep_changed};
use crate::ChatActions;

/// Most characters in a channel's topic.
pub(super) const MAX_TOPIC_CHARS: usize = 1024;

/// The types in the order of the cards, with what each is for.
const TYPES: [(ChannelKind, ChannelGlyph, Key, Key, &str); 4] = [
    (
        ChannelKind::Text,
        ChannelGlyph::Text,
        Key::ChannelTypeText,
        Key::ChannelTypeTextHint,
        "text",
    ),
    (
        ChannelKind::Voice,
        ChannelGlyph::Voice,
        Key::ChannelTypeVoice,
        Key::ChannelTypeVoiceHint,
        "voice",
    ),
    (
        ChannelKind::Announcement,
        ChannelGlyph::Announcement,
        Key::ChannelTypeAnnouncement,
        Key::ChannelTypeAnnouncementHint,
        "announcement",
    ),
    (
        ChannelKind::Forum,
        ChannelGlyph::Forum,
        Key::ChannelTypeForum,
        Key::ChannelTypeForumHint,
        "forum",
    ),
];

impl MenuSource {
    /// "Create Channel": opens the dialog for the group `key` (none:
    /// without a category).
    pub(super) fn create_channel_item(&self, key: Option<&GroupKey>) -> MenuItem {
        let (source, key) = (self.clone(), key.cloned());
        MenuItem::new(Text::new(Key::ChannelCreateMenu), move |window, cx| {
            source.create_channel(key.as_ref(), window, cx);
        })
        .icon(IconName::Plus)
    }

    /// Opens the dialog, on the category of `key`; from the voice channels
    /// without a category, on a voice channel.
    pub(super) fn create_channel(&self, key: Option<&GroupKey>, window: &mut Window, cx: &mut App) {
        let kind = match key {
            Some(GroupKey::VoiceFallback) => ChannelKind::Voice,
            _ => ChannelKind::Text,
        };
        let category = match key {
            Some(GroupKey::Category(id)) => Some(*id),
            _ => None,
        };
        CreateChannel::open(self, kind, category, window, cx);
    }
}

/// The dialog.
struct CreateChannel {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    session: SessionId,
    kind: ChannelKind,
    cards: [FocusHandle; 4],
    name: TextField,
    topic: TextField,
    category: Option<CategoryId>,
    /// What is wrong, and the name it was wrong with.
    error: Option<(Text, String)>,
    busy: bool,
    _subs: Vec<gpui::Subscription>,
}

impl CreateChannel {
    fn open(
        source: &MenuSource,
        kind: ChannelKind,
        category: Option<CategoryId>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let name = TextField::new(name_example(kind), false, window, cx);
        let topic = TextField::new(Text::new(Key::ChannelTopicPlaceholder), false, window, cx);
        let handle = window.window_handle();
        let tree = source.models.read(cx).shown_tree().clone();
        let dialog = cx.new(|cx| {
            let on = |this: &mut Self, ev, _: &mut Window, cx: &mut Context<Self>| match ev {
                FieldEvent::Submit => this.submit(cx),
                FieldEvent::Changed => this.typed(cx),
            };
            let mut subs = vec![
                name.subscribe(window, cx, on),
                topic.subscribe(window, cx, on),
                cx.observe(&tree, |_, _, cx| cx.notify()),
            ];
            let (models, right) = (&source.models, Right::MANAGE_CHANNELS);
            subs.extend(close_without(
                models,
                source.session,
                right,
                Self::close,
                cx,
            ));
            Self {
                models: source.models.clone(),
                chat: Rc::clone(&source.chat),
                host: source.overlay.downgrade(),
                window: handle,
                session: source.session,
                kind,
                cards: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
                name,
                topic,
                category,
                error: None,
                busy: false,
                _subs: subs,
            }
        });
        present(&source.overlay, &dialog, window, cx);
        dialog.read(cx).name.clone().focus(window, cx);
    }

    fn close(&self, cx: &mut Context<Self>) {
        close_later(&self.host, cx.entity_id(), self.window, cx);
    }

    /// The preview follows the name. Enter reports a change too, with the
    /// same text (G-601).
    fn typed(&mut self, cx: &mut Context<Self>) {
        let name = self.name.value(cx);
        self.error.take_if(|e| e.1 != name);
        let typed = !name.is_empty() || !self.topic.value(cx).is_empty();
        keep_changed(&self.host, typed, cx);
        cx.notify();
    }

    fn pick(&mut self, kind: ChannelKind, window: &mut Window, cx: &mut Context<Self>) {
        self.kind = kind;
        (self.name).set_placeholder(name_example(kind), window, cx);
        cx.notify();
    }

    /// The category picked, unless somebody deleted it meanwhile.
    fn category(&self, cx: &App) -> Option<CategoryId> {
        let tree = self.models.read(cx).tree_of(self.session, cx);
        (self.category).filter(|id| tree.is_none_or(|t| t.has_category(*id)))
    }

    fn draft(&self, cx: &App) -> ChannelDraft {
        ChannelDraft {
            name: self.name.value(cx).trim().to_owned(),
            kind: self.kind,
            category: self.category(cx),
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let typed = self.name.value(cx).to_string();
        let topic = self.topic.value(cx).trim().to_owned();
        let draft = self.draft(cx);
        if draft.name.is_empty() {
            self.error = Some((Text::new(Key::ChannelNameRequired), typed));
            cx.notify();
            return;
        }
        // The counters are red.
        if draft.name.chars().count() > MAX_NAME_CHARS || topic.chars().count() > MAX_TOPIC_CHARS {
            return;
        }
        let tree = self.models.read(cx).tree_of(self.session, cx);
        let position = tree.map_or(0, |t| t.next_position(&draft));
        let op = ChannelOp::CreateChannel(NewChannel {
            name: draft.name,
            kind: draft.kind,
            topic,
            category: draft.category,
            position,
        });
        self.busy = true;
        self.error = None;
        cx.notify();
        let answer = self.chat.manage_channels(self.session, op, cx);
        cx.spawn(async move |me, cx| {
            let result = answer.await;
            me.update(cx, |d, cx| {
                d.busy = false;
                match result {
                    Ok(()) => d.close(cx),
                    Err(e) => {
                        let why = channel_change(e, Key::ChannelCreateFailed);
                        d.error = Some((Text::new(why), typed));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The cards that say what each type is for.
    fn types(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let forums = self.models.read(cx).policies(self.session).forums;
        let shown = (TYPES.iter().zip(&self.cards))
            .filter(|((kind, ..), _)| forums || *kind != ChannelKind::Forum);
        let cards = shown.map(|((kind, glyph, label, hint, id), focus)| {
            let (kind, on) = (*kind, *kind == self.kind);
            let id = format!("channel-type-{id}");
            let selector = id.clone();
            div()
                .id(SharedString::from(id))
                .debug_selector(move || selector)
                .track_focus(focus)
                .w(px(226.))
                .flex_grow_1()
                .min_h(px(64.))
                .px(t.space.s3)
                .py(t.space.s2)
                .flex()
                .items_center()
                .gap(t.space.s3)
                .rounded(t.radius.md)
                .border_1()
                .border_color(match (on, focus.is_focused(window)) {
                    (true, _) => c.accent,
                    (false, true) => c.focus_ring,
                    (false, false) => c.border_control,
                })
                .cursor_pointer()
                .when(on, |d| d.bg(c.accent.opacity(0.12)))
                .when(!on, |d| d.hover(move |s| s.bg(c.bg_hover)))
                .on_click(cx.listener(move |this, _, window, cx| this.pick(kind, window, cx)))
                .child(
                    div()
                        .w(px(20.))
                        .flex()
                        .justify_center()
                        .text_size(t.text.lg)
                        .text_color(if on { c.accent } else { c.text_muted })
                        .child(glyph.mark(16.)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(t.text.md)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.header_primary)
                                .child(Text::new(*label).resolve()),
                        )
                        .child(
                            div()
                                .text_size(t.text.sm)
                                .text_color(c.text_muted)
                                .child(Text::new(*hint).resolve()),
                        ),
                )
        });
        div()
            .flex()
            .flex_wrap()
            .gap(t.space.s2)
            .children(cards.collect::<Vec<_>>())
            .into_any_element()
    }

    /// The channel list with the new row in place.
    fn preview(&self, groups: &[ChannelGroup], own: usize, at: usize, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let draft = self.draft(cx);
        let mut rows = Vec::new();
        for (g, group) in groups.iter().enumerate() {
            rows.extend(group_header(group).map(IntoElement::into_any_element));
            let mut own_rows: Vec<AnyElement> = (group.channels.iter())
                .map(|c| {
                    let id = ("preview-channel", c.id.get().unsigned_abs());
                    let name = UserText::new(c.name.to_string());
                    (ChannelRowView::new(id, name, glyph(c)).ground(t.colors.bg_primary))
                        .into_any_element()
                })
                .collect();
            if g == own {
                own_rows.insert(at.min(own_rows.len()), draft_row(&draft, cx));
            }
            rows.extend(own_rows);
        }
        div()
            .debug_selector(|| "channel-preview".into())
            .w(px(236.))
            .flex_none()
            .py(t.space.s4)
            .px(t.space.s2)
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(t.colors.border)
            .child(
                div()
                    .px(t.space.s2)
                    .child(label(&t, Key::ChannelPreview, None)),
            )
            .child(
                div()
                    .id("channel-preview-tree")
                    .h(px(300.))
                    .overflow_y_scroll()
                    .children(rows)
                    .with_bar(Bar::List),
            )
            .child(
                div()
                    .p(t.space.s2)
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::ChannelPreviewLands).resolve()),
            )
            .into_any_element()
    }
}

/// The "+" on the header of the group `key`, whose id is `id`.
pub(super) fn plus(source: &MenuSource, key: &GroupKey, id: &str) -> AnyElement {
    let (source, key) = (source.clone(), key.clone());
    let id = format!("create-channel-{id}");
    let selector = id.clone();
    div()
        .debug_selector(move || selector)
        // The header folds on a click, and is dragged.
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            Button::icon(
                SharedString::from(id),
                IconName::Plus,
                Text::new(Key::ChannelCreateMenu),
            )
            .small()
            .on_click(move |window, cx| {
                cx.stop_propagation();
                source.create_channel(Some(&key), window, cx);
            }),
        )
        .into_any_element()
}

/// In place of the list on a server without channels (UI-113): the way to
/// make the first one for who may, whose menu is `source`.
pub(super) fn no_channels(source: Option<MenuSource>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let title = div()
        .text_size(t.text.lg)
        .font_weight(FontWeight::BOLD)
        .text_color(c.header_primary)
        .child(Text::new(Key::ChannelsEmpty).resolve());
    let what = match source {
        Some(source) => div()
            .debug_selector(|| "create-first-channel".into())
            .child(
                Button::new(
                    "create-first-channel",
                    ButtonKind::Primary,
                    Text::new(Key::ChannelCreateMenu),
                )
                .leading_icon(IconName::Plus)
                .on_click(move |window, cx| source.create_channel(None, window, cx)),
            ),
        None => div()
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(Text::new(Key::ChannelsEmptyHint).resolve()),
    };
    div()
        .debug_selector(|| "no-channels".into())
        .size_full()
        .p(t.space.s4)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(t.space.s3)
        .text_center()
        .child(title)
        .child(what)
        .into_any_element()
}

/// An example for the empty name field.
fn name_example(kind: ChannelKind) -> Text {
    Text::new(match kind {
        ChannelKind::Voice => Key::ChannelNameVoice,
        _ => Key::ChannelNameText,
    })
}

fn group_header(group: &ChannelGroup) -> Option<CategoryHeader> {
    match (&group.key, &group.name) {
        (GroupKey::VoiceFallback, _) => Some(CategoryHeader::text(Text::new(Key::VoiceCategory))),
        (_, Some(name)) => Some(CategoryHeader::named(UserText::new(name.to_string()))),
        _ => None,
    }
}

/// The new channel's row, marked NEW.
fn draft_row(draft: &ChannelDraft, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let mark = TYPES.iter().find(|k| k.0 == draft.kind);
    let mark = mark.map_or(ChannelGlyph::Text, |k| k.1);
    let name = if draft.name.is_empty() {
        Text::new(Key::ChannelPreviewUnnamed).resolve()
    } else {
        SharedString::from(draft.name.clone())
    };
    div()
        .debug_selector(|| "channel-preview-new".into())
        .mx(t.space.s2)
        .px(t.space.s2)
        .py(px(5.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(t.radius.sm)
        .border_1()
        .border_dashed()
        .border_color(c.accent)
        .bg(c.accent.opacity(0.12))
        .text_size(t.text.lg)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.header_primary)
        .child(
            div()
                .w(px(20.))
                .flex()
                .justify_center()
                .child(mark.mark(16.)),
        )
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(
            div()
                .px(px(6.))
                .rounded(t.radius.pill)
                .border_1()
                .border_color(c.accent)
                .text_size(t.text.xs)
                .text_color(c.accent)
                .child(Text::new(Key::ChannelPreviewNew).resolve()),
        )
        .into_any_element()
}

/// The button that shows the category `now` and opens the list of `tree`'s
/// to pick another.
pub(super) fn category_button(
    id: &'static str,
    tree: Option<&ChannelTree>,
    now: Option<CategoryId>,
    pick: impl Fn(Option<CategoryId>, &mut App) + 'static,
) -> AnyElement {
    let pick = Rc::new(pick);
    let on = |category| {
        let pick = Rc::clone(&pick);
        move |_: &mut Window, cx: &mut App| pick(category, cx)
    };
    let none = Text::new(Key::ChannelNoCategory);
    let mut items = vec![MenuItem::new(none.clone(), on(None)).picked(now.is_none())];
    let mut label = UserText::new(none.resolve());
    for c in tree.map_or(&[][..], ChannelTree::categories) {
        let name = UserText::new(c.name.to_string());
        if now == Some(c.id) {
            label = name.clone();
        }
        items.push(MenuItem::user(name, on(Some(c.id))).picked(now == Some(c.id)));
    }
    div()
        .debug_selector(move || id.into())
        .child(
            Button::user(id, ButtonKind::Secondary, label)
                .full_width()
                .caret()
                .with_menu(items),
        )
        .into_any_element()
}

impl Render for CreateChannel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let types = self.types(window, cx);
        let tree = self.models.read(cx).tree_of(self.session, cx);
        let (groups, (own, at)) =
            tree.map_or_else(Default::default, |t| t.with_draft(&self.draft(cx)));
        let place = match groups.get(own) {
            Some(g) if g.key == GroupKey::VoiceFallback => Text::new(Key::VoiceCategory).resolve(),
            Some(ChannelGroup { name: Some(n), .. }) => n.to_string().into(),
            _ => Text::new(Key::ChannelNoCategory).resolve(),
        };
        let name = self.name.value(cx).trim().chars().count();
        let topic = self.topic.value(cx).trim().chars().count();
        let fits = name <= MAX_NAME_CHARS && topic <= MAX_TOPIC_CHARS;
        let (pick, shut, cancel, save) = (
            cx.entity().downgrade(),
            cx.entity().downgrade(),
            cx.entity().downgrade(),
            cx.entity().downgrade(),
        );
        let form = div()
            .flex_1()
            .min_w_0()
            .p(t.space.s5)
            .flex()
            .flex_col()
            .gap(t.space.s4)
            .child(types)
            .child(
                div()
                    .child(label(&t, Key::ChannelName, Some((name, MAX_NAME_CHARS))))
                    .child(self.name.render("channel-name-input".into()))
                    .when_some(self.error.clone(), |d, (e, _)| {
                        d.child(error_line(&t, "create-channel-error", e))
                    }),
            )
            .child(
                div()
                    .child(label(
                        &t,
                        Key::ChannelTopicOptional,
                        Some((topic, MAX_TOPIC_CHARS)),
                    ))
                    .child(self.topic.render("channel-topic-input".into())),
            )
            .child(
                div()
                    .child(label(&t, Key::ChannelCategory, None))
                    .child(category_button(
                        "channel-category",
                        tree,
                        self.category(cx),
                        move |category, cx| {
                            (pick.update(cx, |d, cx| {
                                d.category = category;
                                cx.notify();
                            }))
                            .ok();
                        },
                    )),
            );
        div()
            .debug_selector(|| "create-channel".into())
            .w(px(740.))
            .max_w_full()
            .rounded(t.radius.lg)
            .bg(c.bg_primary)
            .border_1()
            .border_color(c.border)
            .child(
                div()
                    .px(t.space.s5)
                    .py(t.space.s3)
                    .flex()
                    .items_center()
                    .gap(t.space.s3)
                    .border_b_1()
                    .border_color(c.border)
                    .child(
                        div()
                            .text_size(t.text.xl)
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(Text::new(Key::ChannelCreate).resolve()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(t.text.sm)
                            .text_color(c.text_muted)
                            .child(
                                Text::new(Key::ChannelCreateIn)
                                    .arg("group", place.to_string())
                                    .resolve(),
                            ),
                    )
                    .child(
                        Button::icon(
                            "create-channel-close",
                            IconName::X,
                            Text::new(Key::AccountSecurityClose),
                        )
                        .small()
                        .on_click(move |_, cx| {
                            shut.update(cx, |d, cx| d.close(cx)).ok();
                        }),
                    ),
            )
            .child(
                div()
                    .id("create-channel-body")
                    .max_h(window.viewport_size().height - px(170.))
                    .overflow_y_scroll()
                    // The row is what scrolls: as the scroller itself it
                    // would be cut to the window.
                    .child(
                        div()
                            .flex()
                            .child(form)
                            .child(self.preview(&groups, own, at, cx)),
                    )
                    .with_bar(Bar::Page),
            )
            .child(
                div()
                    .px(t.space.s5)
                    .pb(t.space.s4)
                    .border_t_1()
                    .border_color(c.border)
                    .child(
                        buttons(
                            &t,
                            "create-channel",
                            Text::new(Key::ChannelCreate),
                            fits,
                            self.busy,
                            move |_, cx| {
                                cancel.update(cx, |d, cx| d.close(cx)).ok();
                            },
                            move |_, cx| {
                                save.update(cx, |d, cx| d.submit(cx)).ok();
                            },
                        )
                        .mt(t.space.s4),
                    ),
            )
    }
}
