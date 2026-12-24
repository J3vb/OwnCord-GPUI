//! Appearance > Your themes (UI-126): the themes the user made or imported,
//! each to use, copy, save as a file or delete. Rules and wording as the
//! current client's (J3vb/OwnCord
//! `Client/src/features/custom-themes/customThemeSection.ts`).

use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Pixels, Point, ScrollHandle, SharedString, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::themes::{MAX_THEMES, SavedTheme, ThemeError};
use owncord_services::ThemeDesk;
use owncord_services::themes::{css, problem, tokens};
use owncord_ui::{
    Button, ButtonKind, ConfirmDialog, Key, OverlayHost, Text, Theme, Toast, ToastKind,
};

use crate::pages::section_with;
use crate::search::marked;
use crate::theme_editor::{EditorClosed, ThemeDraft, ThemeEditor};
use crate::theme_picture::PicturePart;
use crate::your_games::named;

/// The list, for the Appearance page.
pub struct OwnThemes {
    desk: Option<Entity<ThemeDesk>>,
    overlay: Entity<OverlayHost>,
    /// The theme being made or changed; it takes the page's place.
    editor: Option<(Entity<ThemeEditor>, [Subscription; 2])>,
    scroll: ScrollHandle,
    /// Where the page was before the editor opened.
    place: Point<Pixels>,
    _changes: Option<Subscription>,
}

impl OwnThemes {
    /// The list of the app's themes; dialogs show on `overlay`, and
    /// `scroll` is the page's.
    pub(crate) fn new(
        overlay: Entity<OverlayHost>,
        scroll: ScrollHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let desk = ThemeDesk::get(cx);
        let changes = desk.as_ref().map(|d| cx.observe(d, |_, _, cx| cx.notify()));
        // A closing window takes the editor along without leaving it.
        cx.on_release(|this: &mut Self, cx| {
            if let Some(kept) = this.editor().and_then(|e| e.read(cx).kept(cx)) {
                cx.set_global(kept);
            }
        })
        .detach();
        Self {
            desk,
            overlay,
            editor: None,
            scroll,
            place: Point::default(),
            _changes: changes,
        }
    }

    /// The open editor.
    pub(crate) fn editor(&self) -> Option<&Entity<ThemeEditor>> {
        self.editor.as_ref().map(|(editor, _)| editor)
    }

    /// Whether leaving the page would lose something.
    pub(crate) fn dirty(&self, cx: &App) -> bool {
        self.editor().is_some_and(|e| e.read(cx).dirty(cx))
    }

    /// Opens the editor on `theme`, or on a new one.
    pub(crate) fn edit(
        &mut self,
        theme: Option<SavedTheme>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(desk) = self.desk.clone() else {
            return;
        };
        let editor = cx.new(|cx| ThemeEditor::new(desk, theme, window, cx));
        self.open_editor(editor, cx);
    }

    /// Opens the editor again on the changes a closed window left.
    pub(crate) fn resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() || !cx.has_global::<ThemeDraft>() {
            return;
        }
        let Some(desk) = self.desk.clone() else {
            return;
        };
        let kept = cx.remove_global::<ThemeDraft>();
        let editor = cx.new(|cx| ThemeEditor::resume(desk, kept, window, cx));
        self.open_editor(editor, cx);
    }

    fn open_editor(&mut self, editor: Entity<ThemeEditor>, cx: &mut Context<Self>) {
        let subs = [
            cx.observe(&editor, |_, _, cx| cx.notify()),
            cx.subscribe(&editor, |this, _, _: &EditorClosed, cx| {
                this.close_editor(cx)
            }),
        ];
        self.editor = Some((editor, subs));
        self.place = self.scroll.offset();
        self.scroll.set_offset(Point::default());
        cx.notify();
    }

    /// Back to the page; what was not saved is gone.
    pub(crate) fn close_editor(&mut self, cx: &mut Context<Self>) {
        if let Some((editor, _)) = self.editor.take() {
            let picture = editor.read(cx).picture_part();
            picture.update(cx, PicturePart::close);
            if let Some(desk) = &self.desk {
                desk.read(cx).tidy_pictures(cx);
            }
            self.scroll.set_offset(self.place);
            cx.notify();
        }
    }

    /// The section; nothing without the app's themes.
    pub(crate) fn section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.desk.as_ref()?.read(cx).store().clone();
        let t = *Theme::of(cx);
        let (themes, active) = (store.list(), store.active().map(|a| a.id));
        let note = |text: Text| {
            div()
                .py(px(10.))
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(marked(text.resolve(), cx))
                .into_any_element()
        };
        let mut rows = vec![note(Text::new(Key::OwnThemesDesc))];
        if themes.is_empty() {
            rows.push(note(Text::new(Key::OwnThemesEmpty)));
        }
        let full = themes.len() >= MAX_THEMES;
        // Why New theme and Import take no click.
        if full {
            let why = note(problem(ThemeError::Full));
            rows.push(named("own-themes-full", why).into_any_element());
        }
        rows.extend(themes.into_iter().map(|theme| {
            let on = active.as_ref() == Some(&theme.id);
            self.row(theme, on, cx)
        }));
        let import = Button::new(
            "own-theme-import",
            ButtonKind::Secondary,
            Text::new(Key::ThemeImport),
        )
        .small()
        .disabled(full)
        .on_click(|_, cx| ThemeDesk::import(cx));
        let me = cx.entity().downgrade();
        let new = Button::new(
            "own-theme-new",
            ButtonKind::Secondary,
            Text::new(Key::ThemeNew),
        )
        .small()
        .disabled(full)
        .on_click(move |window, cx| {
            me.update(cx, |me, cx| me.edit(None, window, cx)).ok();
        });
        let aside = div()
            .font_weight(gpui::FontWeight::NORMAL)
            .flex()
            .gap(px(8.))
            .child(named("own-theme-new", new))
            .child(named("own-theme-import", import))
            .into_any_element();
        Some(section_with(Key::OwnThemes, Some(aside), rows, cx))
    }

    fn row(&self, theme: SavedTheme, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let look = tokens(&theme).colors;
        let strip = [look.bg_tertiary, look.bg_primary, look.accent];
        let theme = std::rc::Rc::new(theme);
        let id = |what: &str| SharedString::from(format!("own-theme-{what}-{}", theme.id));
        let button = |what: &str, label| {
            Button::new(id(what), ButtonKind::Secondary, Text::new(label)).small()
        };
        let desk = self.desk.clone();
        let of = std::rc::Rc::clone(&theme);
        let use_it = button("use", if on { Key::ThemeTurnOff } else { Key::ThemeUse }).on_click(
            move |_, cx| {
                if let Some(desk) = &desk {
                    desk.update(cx, |d, cx| {
                        if on {
                            d.turn_off(cx);
                        } else {
                            d.start(&of.id, cx);
                        }
                    });
                }
            },
        );
        let (of, me) = (std::rc::Rc::clone(&theme), cx.entity().downgrade());
        let edit = button("edit", Key::ThemeEdit).on_click(move |window, cx| {
            let theme = Some((*of).clone());
            me.update(cx, |me, cx| me.edit(theme, window, cx)).ok();
        });
        let of = std::rc::Rc::clone(&theme);
        let copy = button("copy", Key::ThemeCopy).on_click(move |_, cx: &mut App| {
            cx.write_to_clipboard(ClipboardItem::new_string(css(&of)));
            Toast::new(ToastKind::Success, Text::new(Key::ThemeCopied)).show(cx);
        });
        let of = std::rc::Rc::clone(&theme);
        let export =
            button("export", Key::ThemeExport).on_click(move |_, cx| ThemeDesk::export(&of, cx));
        let (of, me) = (std::rc::Rc::clone(&theme), cx.entity().downgrade());
        let delete = button("delete", Key::ThemeDelete).on_click(move |window, cx| {
            me.update(cx, |me, cx| me.ask_delete(&of, window, cx)).ok();
        });
        let sel = id("row").to_string();
        div()
            .debug_selector(move || sel.clone())
            .py(px(8.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .rounded(px(3.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(c.border_strong)
                    .children(strip.map(|color| div().w(px(14.)).h(px(24.)).bg(color))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.))
                    .truncate()
                    .text_size(t.text.sm)
                    .text_color(c.text_normal)
                    .child(theme.name.clone()),
            )
            .when(on, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(t.text.xs)
                        .text_color(c.text_positive)
                        .child(Text::new(Key::ThemeInUse).resolve()),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .max_w_full()
                    .gap(px(6.))
                    .child(named(id("use"), use_it))
                    .child(named(id("edit"), edit))
                    .child(named(id("copy"), copy))
                    .child(named(id("export"), export))
                    .child(named(id("delete"), delete)),
            )
            .into_any_element()
    }

    fn ask_delete(&mut self, theme: &SavedTheme, window: &mut Window, cx: &mut Context<Self>) {
        let (desk, id) = (self.desk.clone(), theme.id.clone());
        ConfirmDialog::ask(
            &self.overlay,
            "own-theme-delete",
            Text::new(Key::ThemeDeleteTitle).arg("name", theme.name.clone()),
            vec![Text::new(Key::ThemeDeleteBody)],
            Text::new(Key::ThemeDelete),
            ButtonKind::Danger,
            move |_, cx| {
                if let Some(desk) = &desk {
                    desk.update(cx, |d, cx| d.delete(&id, cx));
                }
            },
            window,
            cx,
        );
    }
}
