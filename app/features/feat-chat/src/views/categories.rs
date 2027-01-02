//! Creating, renaming, moving and deleting categories (UI-111), for someone
//! who manages the channels. The server is asked and nothing changes here
//! before it tells everybody.
//!
//! The rules and the texts are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/channels/categoryActions.ts`, `CategoryModals.ts` and
//! `sidebar/categoryMenu.ts`.

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, FontWeight, IntoElement, ParentElement as _,
    Render, Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _,
};
use owncord_client::ChannelError;
use owncord_client::types::{CategoryId, ChannelOp, SessionId};
use owncord_ui::dialog::{buttons, card, closable_title, close_later, error_line, tell_if_closed};
use owncord_ui::kit::{ButtonKind, IconName, MenuItem};
use owncord_ui::{
    ConfirmDialog, FieldEvent, Key, OverlayHost, Text, TextField, Theme, Toast, ToastKind,
};
use owncord_viewmodel::{GroupKey, Right};

use super::channel_menu::MenuSource;
use super::questions;
use super::refused::{channel_change, close_without, keep_changed};
use crate::ChatActions;

/// The server's cap on a category name.
const MAX_NAME_CHARS: usize = 100;

/// What to say when the server refused `op`.
fn refusal(op: &ChannelOp, error: ChannelError) -> Key {
    let failed = match op {
        ChannelOp::CreateCategory { .. } => Key::CategoryCreateFailed,
        ChannelOp::RenameCategory { .. } => Key::CategoryRenameFailed,
        ChannelOp::DeleteCategory { .. } => Key::CategoryDeleteFailed,
        ChannelOp::DeleteChannel { .. } => Key::ChannelDeleteFailed,
        _ => Key::CategoryOrderFailed,
    };
    match error {
        ChannelError::NameTaken => Key::CategoryNameTaken,
        _ => channel_change(error, failed),
    }
}

/// Asks the server for `op`; a refusal shows as a toast.
pub(super) fn ask_server(
    chat: &Rc<dyn ChatActions>,
    session: SessionId,
    op: ChannelOp,
    cx: &mut App,
) {
    let answer = chat.manage_channels(session, op.clone(), cx);
    cx.spawn(async move |cx| {
        let Err(error) = answer.await else {
            return;
        };
        let kind = match error {
            ChannelError::Stale => ToastKind::Info,
            _ => ToastKind::Error,
        };
        cx.update(|cx| Toast::new(kind, Text::new(refusal(&op, error))).show(cx));
    })
    .detach();
}

impl MenuSource {
    /// Opens the dialog that names a new category.
    pub(super) fn create_category_item(&self) -> MenuItem {
        let source = self.clone();
        MenuItem::new(Text::new(Key::CategoryCreate), move |window, cx| {
            CategoryDialog::open(&source, None, window, cx);
        })
        .icon(IconName::FolderPlus)
    }

    /// What a manager's menu of the category header `key` offers besides
    /// reading and folding; empty for everybody else and for the pinned
    /// channels, which are no category.
    pub(super) fn manage_category(&self, key: &GroupKey, cx: &App) -> Vec<MenuItem> {
        let m = self.models.read(cx);
        let manages = m.rights(self.session, cx).has(Right::MANAGE_CHANNELS);
        if !manages || *key == GroupKey::Pinned {
            return Vec::new();
        }
        let Some(overlay) = self.overlay.upgrade() else {
            return Vec::new();
        };
        let session = self.session;
        let mut items = vec![
            MenuItem::separator(),
            self.create_channel_item(Some(key)),
            self.create_category_item(),
        ];
        // Only a category: the voice group is none.
        let tree = m.shown_tree().read(cx);
        let GroupKey::Category(category) = *key else {
            return items;
        };
        let known = tree.known_categories();
        let Some((_, name)) = known.iter().find(|(id, _)| *id == category) else {
            return items;
        };
        let (host, chat, name) = (overlay, Rc::clone(&self.chat), name.to_string());
        let rename = {
            let (source, name) = (self.clone(), name.clone());
            MenuItem::new(Text::new(Key::CategoryRename), move |window, cx| {
                let of = Some((category, name.clone()));
                CategoryDialog::open(&source, of, window, cx);
            })
            .icon(IconName::Pencil)
        };
        let step = |label, icon, down| {
            let (models, chat) = (self.models.clone(), Rc::clone(&chat));
            let none = tree.category_moved(category, down).is_none();
            MenuItem::new(Text::new(label), move |_, cx| {
                // The order of this moment: it may have changed since the
                // menu opened, and so may the server on screen.
                let tree = models.read(cx).tree_of(session, cx);
                if let Some(order) = tree.and_then(|t| t.category_moved(category, down)) {
                    ask_server(&chat, session, ChannelOp::OrderCategories { order }, cx);
                }
            })
            .icon(icon)
            .disabled(none)
        };
        let up = step(Key::CategoryMoveUp, IconName::ArrowUp, false);
        let down = step(Key::CategoryMoveDown, IconName::ArrowDown, true);
        let delete = MenuItem::new(Text::new(Key::CategoryDelete), move |window, cx| {
            let chat = Rc::clone(&chat);
            ConfirmDialog::ask(
                &host,
                "delete-category",
                questions::delete_category(name.clone()),
                ButtonKind::Danger,
                move |_, cx| {
                    ask_server(&chat, session, ChannelOp::DeleteCategory { category }, cx);
                },
                window,
                cx,
            );
        })
        .icon(IconName::Trash)
        .danger();
        items.extend([rename, up, down, delete]);
        items
    }
}

/// "Create Category" and "Rename Category": one line. A refusal shows in
/// place and keeps what was typed.
struct CategoryDialog {
    chat: Rc<dyn ChatActions>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    session: SessionId,
    /// The category to rename and its name; `None` makes a new one.
    of: Option<(CategoryId, String)>,
    field: TextField,
    /// What is wrong, and the text it was wrong with.
    error: Option<(Text, String)>,
    busy: bool,
    _subs: Vec<gpui::Subscription>,
}

impl CategoryDialog {
    fn open(
        source: &MenuSource,
        of: Option<(CategoryId, String)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let placeholder = Text::new(Key::CategoryNamePlaceholder);
        let field = TextField::new(placeholder, false, window, cx);
        if let Some((_, name)) = &of {
            field.set_value(name.clone(), window, cx);
        }
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let events = field.subscribe(window, cx, |this: &mut Self, ev, _, cx| match ev {
                FieldEvent::Submit => this.submit(cx),
                // Enter reports a change too, with the same text (G-601).
                FieldEvent::Changed => {
                    let name = this.field.value(cx);
                    let was = this.of.as_ref().map_or("", |(_, name)| name);
                    keep_changed(&this.host, *name != *was, cx);
                    if this.error.take_if(|e| e.1 != name).is_some() {
                        cx.notify();
                    }
                }
            });
            let mut subs = vec![events];
            let (models, right) = (&source.models, Right::MANAGE_CHANNELS);
            subs.extend(close_without(
                models,
                source.session,
                right,
                Self::close,
                cx,
            ));
            Self {
                chat: Rc::clone(&source.chat),
                host: source.overlay.clone(),
                window: handle,
                session: source.session,
                of,
                field,
                error: None,
                busy: false,
                _subs: subs,
            }
        });
        source.show(&dialog, window, cx);
        dialog.read(cx).field.clone().focus(window, cx);
    }

    fn close(&self, cx: &mut Context<Self>) {
        close_later(&self.host, cx.entity_id(), self.window, cx);
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let typed = self.field.value(cx).to_string();
        let name = typed.trim().to_owned();
        let wrong = if name.is_empty() {
            Some(Text::new(Key::CategoryNameRequired))
        } else if name.chars().count() > MAX_NAME_CHARS {
            Some(Text::new(Key::CategoryNameTooLong).arg("max", MAX_NAME_CHARS.to_string()))
        } else {
            None
        };
        if wrong.is_some() {
            self.error = wrong.map(|w| (w, typed));
            cx.notify();
            return;
        }
        let op = match &self.of {
            Some((_, old)) if *old == name => return self.close(cx),
            Some((category, _)) => ChannelOp::RenameCategory {
                category: *category,
                name,
            },
            None => ChannelOp::CreateCategory { name },
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        let answer = (self.chat).manage_channels(self.session, op.clone(), cx);
        cx.spawn(async move |me, cx| {
            let why = answer.await.err().map(|e| Text::new(refusal(&op, e)));
            let told = me.update(cx, |d, cx| {
                d.busy = false;
                match why.clone() {
                    None => d.close(cx),
                    Some(why) => d.error = Some((why, typed)),
                }
                cx.notify();
            });
            cx.update(|cx| tell_if_closed(&told, why, cx));
        })
        .detach();
    }
}

impl Render for CategoryDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (shut, cancel, save) = (
            cx.entity().downgrade(),
            cx.entity().downgrade(),
            cx.entity().downgrade(),
        );
        let (title, saving) = match self.of {
            Some(_) => (Key::CategoryRename, Key::BusySaving),
            None => (Key::CategoryCreate, Key::BusyCreating),
        };
        let head = closable_title(&t, Text::new(title), "category-name-close", move |_, cx| {
            shut.update(cx, |d, cx| d.close(cx)).ok();
        });
        card(&t)
            .child(head)
            .child(
                div()
                    .mb(t.space.s2)
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::CategoryName).resolve().to_uppercase()),
            )
            .child(self.field.render("category-name-input".into()))
            .when_some(self.error.clone(), |d, (e, _)| {
                d.child(error_line(&t, "category-name-error", e))
            })
            .child(buttons(
                &t,
                "category-name",
                Text::new(title.or_busy(self.busy, saving)),
                true,
                self.busy,
                move |_, cx| {
                    cancel.update(cx, |d, cx| d.close(cx)).ok();
                },
                move |_, cx| {
                    save.update(cx, |d, cx| d.submit(cx)).ok();
                },
            ))
    }
}
