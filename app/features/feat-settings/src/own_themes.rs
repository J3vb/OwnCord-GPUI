//! Appearance > Your themes (UI-126): the themes the user made or imported,
//! each to use, copy, save as a file or delete. Rules and wording as the
//! current client's (J3vb/OwnCord
//! `Client/src/features/custom-themes/customThemeSection.ts`).

use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::themes::{MAX_THEMES, SavedTheme};
use owncord_services::ThemeDesk;
use owncord_services::themes::{css, tokens};
use owncord_ui::{
    Button, ButtonKind, ConfirmDialog, Key, OverlayHost, Text, Theme, Toast, ToastKind,
};

use crate::pages::section_with;
use crate::search::marked;
use crate::your_games::named;

/// The list, for the Appearance page.
pub struct OwnThemes {
    desk: Option<Entity<ThemeDesk>>,
    overlay: Entity<OverlayHost>,
    _changes: Option<Subscription>,
}

impl OwnThemes {
    /// The list of the app's themes; dialogs show on `overlay`.
    pub fn new(overlay: Entity<OverlayHost>, cx: &mut Context<Self>) -> Self {
        let desk = ThemeDesk::get(cx);
        let changes = desk.as_ref().map(|d| cx.observe(d, |_, _, cx| cx.notify()));
        Self {
            desk,
            overlay,
            _changes: changes,
        }
    }

    /// The section; nothing without the app's themes.
    pub(crate) fn section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.desk.as_ref()?.read(cx).store().clone();
        let t = *Theme::of(cx);
        let (themes, active) = (store.list(), store.active().map(|a| a.id));
        let note = |key| {
            div()
                .py(px(10.))
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(marked(Text::new(key).resolve(), cx))
                .into_any_element()
        };
        let mut rows = vec![note(Key::OwnThemesDesc)];
        if themes.is_empty() {
            rows.push(note(Key::OwnThemesEmpty));
        }
        let full = themes.len() >= MAX_THEMES;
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
        let aside = div()
            .flex()
            .gap(px(8.))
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
                    .gap(px(6.))
                    .child(named(id("use"), use_it))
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
