//! The editor of one of the user's own themes (UI-126): a name, the built-in
//! theme it starts from, eight colours to click and a small picture of the
//! app drawn with them. Nothing changes outside it before Save.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Styled as _, Subscription, Window, div, px,
};
use owncord_client::themes::SavedTheme;
use owncord_services::ThemeDesk;
use owncord_services::themes::{base_now, problem, tokens};
use owncord_ui::color_field::ColorField;
use owncord_ui::kit::{FieldEvent, TextField};
use owncord_ui::theme::{PICKED, follows, to_hex};
use owncord_ui::{Button, ButtonKind, Key, MenuItem, Text, Theme};

use crate::pages::{THEME_TILES, section};
use crate::theme_picture::PicturePart;
use crate::theme_preview;
use crate::your_games::named;

/// The colours to pick, in [`PICKED`]'s order: each one's name in a theme,
/// its field and its label. Two columns, read across.
const COLORS: [(&str, &str, Key); PICKED.len()] = [
    (PICKED[0], "own-theme-chat", Key::ThemeColorChat),
    (PICKED[1], "own-theme-text", Key::ThemeColorText),
    (PICKED[2], "own-theme-side", Key::ThemeColorSide),
    (PICKED[3], "own-theme-quiet", Key::ThemeColorQuiet),
    (PICKED[4], "own-theme-frame", Key::ThemeColorFrame),
    (PICKED[5], "own-theme-accent", Key::ThemeColorAccent),
    (PICKED[6], "own-theme-fields", Key::ThemeColorFields),
    (PICKED[7], "own-theme-links", Key::ThemeColorLinks),
];

/// A theme left unsaved when the settings window went away without being
/// left, as when it goes to the tray. It lives as long as the app.
pub(crate) struct Unsaved {
    start: SavedTheme,
    draft: SavedTheme,
}

impl gpui::Global for Unsaved {}

/// The editor is done: saved or cancelled.
pub(crate) struct EditorClosed;

pub(crate) struct ThemeEditor {
    desk: Entity<ThemeDesk>,
    /// The theme as it was opened.
    start: SavedTheme,
    /// As it is now, but for its name.
    draft: SavedTheme,
    name: TextField,
    colors: HashMap<&'static str, ColorField>,
    picture: Entity<PicturePart>,
    error: Option<Text>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<EditorClosed> for ThemeEditor {}

impl ThemeEditor {
    /// Edits `theme`, or a new one from the built-in theme on screen.
    pub(crate) fn new(
        desk: Entity<ThemeDesk>,
        theme: Option<SavedTheme>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let start = theme.unwrap_or_else(|| SavedTheme {
            base: base_now(cx),
            ..SavedTheme::default()
        });
        let this = Self::on(desk, start.clone(), start, window, cx);
        this.name.focus(window, cx);
        this
    }

    /// Goes on with the theme the last window left unsaved.
    pub(crate) fn resume(
        desk: Entity<ThemeDesk>,
        kept: Unsaved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::on(desk, kept.start, kept.draft, window, cx)
    }

    /// What was changed and not saved.
    pub(crate) fn unsaved(&self, cx: &App) -> Option<Unsaved> {
        self.dirty(cx).then(|| Unsaved {
            start: self.start.clone(),
            draft: SavedTheme {
                name: self.name.value(cx).to_string(),
                ..self.draft.clone()
            },
        })
    }

    fn on(
        desk: Entity<ThemeDesk>,
        start: SavedTheme,
        mut draft: SavedTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = TextField::new(Text::new(Key::ThemeName), false, window, cx);
        let typed = std::mem::replace(&mut draft.name, start.name.clone());
        name.set_value(typed, window, cx);
        let mut subs = vec![
            name.subscribe(window, cx, |this: &mut Self, ev, window, cx| {
                this.error = None;
                if matches!(ev, FieldEvent::Submit) {
                    this.save(window, cx);
                }
                cx.notify();
            }),
        ];
        let colors: HashMap<&'static str, ColorField> = COLORS
            .iter()
            .map(|&(color, ..)| {
                let field = ColorField::new(Text::new(Key::ThemeColorOfBase), window, cx);
                subs.extend(field.subscribe(
                    window,
                    cx,
                    move |this: &mut Self, hex, window, cx| {
                        this.pick(color, hex, window, cx);
                    },
                ));
                (color, field)
            })
            .collect();
        let picture =
            cx.new(|cx| PicturePart::new(desk.clone(), draft.picture.clone(), window, cx));
        subs.push(cx.observe(&picture, |this, picture, cx| {
            this.draft.picture = picture.read(cx).now().cloned();
            cx.notify();
        }));
        let this = Self {
            desk,
            draft,
            start,
            name,
            colors,
            picture,
            error: None,
            _subs: subs,
        };
        this.show_colors(None, window, cx);
        this
    }

    /// Whether leaving now would lose something.
    pub(crate) fn dirty(&self, cx: &App) -> bool {
        self.draft != self.start || self.name.value(cx).trim() != self.start.name
    }

    /// The part with the picture.
    pub(crate) fn picture_part(&self) -> Entity<PicturePart> {
        self.picture.clone()
    }

    /// The colour `name` as it is drawn, `#rrggbb`.
    fn drawn(&self, name: &str) -> String {
        let color = tokens(&self.draft).colors.named(name).unwrap_or_default();
        let mut hex = to_hex(color);
        // A field has no place for how much shows through.
        hex.truncate(7);
        hex
    }

    /// Puts every colour in its field, but for `except`: the one the user
    /// is typing in.
    fn show_colors(&self, except: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        for (name, field) in &self.colors {
            if Some(*name) != except {
                field.set_value(&self.drawn(name), window, cx);
            }
        }
    }

    /// `name` becomes `hex`, or the built-in theme's colour again when it is
    /// empty. What followed from it follows the new one.
    fn pick(&mut self, name: &'static str, hex: &str, window: &mut Window, cx: &mut Context<Self>) {
        if hex.is_empty() {
            if self.draft.colors.remove(name).is_none() {
                return;
            }
        } else {
            // Also when a field repeats what it was given.
            if self.drawn(name) == hex {
                return;
            }
            self.draft.colors.insert(name.to_owned(), hex.to_owned());
        }
        self.draft.colors.retain(|other, _| !follows(other, name));
        self.show_colors(Some(name), window, cx);
        cx.notify();
    }

    /// Starts from the built-in theme `base`; colours picked already stay.
    fn start_from(&mut self, base: &str, window: &mut Window, cx: &mut Context<Self>) {
        base.clone_into(&mut self.draft.base);
        self.show_colors(None, window, cx);
        cx.notify();
    }

    fn save(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let mut theme = self.draft.clone();
        theme.name = self.name.value(cx).to_string();
        let store = self.desk.read(cx).store().clone();
        match store.save(theme) {
            Ok(_) => cx.emit(EditorClosed),
            Err(why) => {
                self.error = Some(problem(why));
                cx.notify();
            }
        }
    }

    /// What stays in sight over the page: the name, the buttons and the
    /// small picture of the app.
    pub(crate) fn head(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let me = cx.entity().downgrade();
        let cancel = Button::new(
            "own-theme-cancel",
            ButtonKind::Secondary,
            Text::new(Key::Cancel),
        )
        .on_click({
            let me = me.clone();
            move |_, cx| {
                me.update(cx, |_, cx| cx.emit(EditorClosed)).ok();
            }
        });
        let save = Button::new(
            "own-theme-save",
            ButtonKind::Primary,
            Text::new(Key::AccountNameSave),
        )
        .disabled(self.picture.read(cx).working())
        .on_click(move |window, cx| {
            me.update(cx, |this, cx| this.save(window, cx)).ok();
        });
        let label = |key| {
            div()
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(Text::new(key).resolve())
        };
        div()
            .debug_selector(|| "own-theme-editor".into())
            .pb(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(label(Key::ThemeName))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .debug_selector(|| "own-theme-name".into())
                            .w(px(260.))
                            .max_w_full()
                            .child(self.name.render("own-theme-name".into())),
                    )
                    .child(div().flex_1())
                    .child(named("own-theme-cancel", cancel))
                    .child(named("own-theme-save", save)),
            )
            .children(self.error.as_ref().map(|e| {
                div()
                    .debug_selector(|| "own-theme-error".into())
                    .text_size(t.text.sm)
                    .text_color(c.text_danger)
                    .child(e.resolve())
            }))
            .children(self.start.id.is_empty().then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(label(Key::ThemeStartFrom))
                    .child(self.bases(cx))
            }))
            .child(theme_preview::sample(
                &tokens(&self.draft),
                self.picture.read(cx).shown(),
                cx,
            ))
            .into_any_element()
    }

    /// The built-in themes to start from.
    fn bases(&self, cx: &Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let built_in = || THEME_TILES.iter().filter(|(value, _)| *value != "system");
        let shown = built_in()
            .find(|(value, _)| *value == self.draft.base)
            .map_or(Key::ThemeDark, |(_, label)| *label);
        let items = built_in()
            .map(|&(value, label)| {
                let me = me.clone();
                MenuItem::new(Text::new(label), move |window, cx| {
                    me.update(cx, |this, cx| this.start_from(value, window, cx))
                        .ok();
                })
                .checked(value == self.draft.base)
            })
            .collect();
        div()
            .debug_selector(|| "own-theme-base".into())
            .child(
                Button::new("own-theme-base", ButtonKind::Secondary, Text::new(shown))
                    .small()
                    .caret()
                    .with_menu(items),
            )
            .into_any_element()
    }

    /// The parts that scroll.
    pub(crate) fn sections(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let cell = |&(name, id, label): &(&'static str, &'static str, Key)| {
            div()
                .flex_1()
                // Two of them beside each other, or one under the other.
                .min_w(px(200.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(t.text.sm)
                        .text_color(t.colors.text_normal)
                        .child(Text::new(label).resolve()),
                )
                .children(self.colors.get(name).map(|f| f.render(id, window, cx)))
        };
        let rows: Vec<AnyElement> = COLORS
            .chunks(2)
            .map(|pair| {
                div()
                    .py(px(6.))
                    .flex()
                    .flex_wrap()
                    .gap_x(px(28.))
                    .gap_y(px(12.))
                    .children(pair.iter().map(cell))
                    .into_any_element()
            })
            .collect();
        vec![
            section(Key::ThemeColors, rows, cx),
            self.picture.update(cx, |p, cx| p.section(cx)),
        ]
    }
}
