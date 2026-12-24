//! Advanced > Activity (UI-128): sharing the running game, and the games of
//! this computer, each to rename, hide or (one the user added) remove. Rules
//! and wording as the current client's (J3vb/OwnCord
//! `Client/src/features/settings/GameActivityGames.ts`).

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, div, px,
};
use owncord_client::games::{GameRow, ListedProgram, SEES_GAMES};
use owncord_client::settings::registry;
use owncord_services::{GameDesk, GameNow};
use owncord_ui::kit::IconName;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Button, ButtonKind, FieldEvent, Key, Text, TextField, Theme, UserText};

use crate::controls::{SetSwitch, on_off};
use crate::pages::{Setting, section, section_with};
use crate::search::marked;
use crate::window::SettingsWindow;

/// `control` under the name `id` in the tests' picture of the window.
pub(crate) fn named(id: impl Into<String>, control: impl gpui::IntoElement) -> gpui::Div {
    let id = id.into();
    div().debug_selector(move || id.clone()).child(control)
}

/// Sharing the game.
pub(crate) const SHARE: Setting =
    Setting::noted(registry::SHARE_GAME, Key::ShareGame, Key::ShareGameDesc);

/// What the page says besides its settings, for the search.
pub(crate) const TEXTS: &[Key] = if SEES_GAMES {
    &[Key::Activity, Key::YourGames, Key::YourGamesDesc]
} else {
    &[]
};

/// The one thing open in the list.
enum Open {
    /// The name others see for `game`.
    Rename {
        game: String,
        field: TextField,
        problem: Option<Key>,
        _events: Subscription,
    },
    /// The running programs; `None` until they are read.
    Pick {
        programs: Option<Vec<ListedProgram>>,
        filter: TextField,
        _events: Subscription,
        _read: Task<()>,
    },
    /// The name of the program picked.
    Name {
        program: ListedProgram,
        field: TextField,
        problem: Option<Key>,
        _events: Subscription,
    },
}

/// The list, for the Advanced page.
pub struct YourGames {
    desk: Option<Entity<GameDesk>>,
    open: Option<Open>,
    /// The On and Off of each game's switch.
    switches: HashMap<String, [FocusHandle; 2]>,
    changes: Option<Subscription>,
}

fn note(text: Text, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .py(px(10.))
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(marked(text.resolve(), cx))
        .into_any_element()
}

impl YourGames {
    pub(crate) fn new() -> Self {
        Self {
            desk: None,
            open: None,
            switches: HashMap::new(),
            changes: None,
        }
    }

    /// Closes the open field or list; `false` when there was none.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = self.open.take().is_some();
        if closed {
            cx.notify();
        }
        closed
    }

    fn rename(&mut self, row: &GameRow, window: &mut Window, cx: &mut Context<Self>) {
        let field = TextField::new(
            Text::new(Key::GameNameFor).arg("game", row.game.clone()),
            false,
            window,
            cx,
        );
        field.set_value(row.shown.clone(), window, cx);
        field.focus_all(window, cx);
        let events = field.subscribe(window, cx, |this, ev, _, cx| match ev {
            FieldEvent::Submit => this.save_name(cx),
            FieldEvent::Changed => this.name_problem(None, cx),
        });
        self.open = Some(Open::Rename {
            game: row.game.clone(),
            field,
            problem: None,
            _events: events,
        });
        cx.notify();
    }

    fn save_name(&mut self, cx: &mut Context<Self>) {
        if let (Some(Open::Rename { game, field, .. }), Some(desk)) = (&self.open, &self.desk)
            && !desk.read(cx).store().rename(game, &field.value(cx))
        {
            self.name_problem(Some(Key::GameBadName), cx);
            return;
        }
        self.close(cx);
    }

    /// Why the name in the open field was not taken; nothing once it changes.
    fn name_problem(&mut self, why: Option<Key>, cx: &mut Context<Self>) {
        if let Some(Open::Name { problem, .. } | Open::Rename { problem, .. }) = &mut self.open {
            *problem = why;
            cx.notify();
        }
    }

    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(desk) = &self.desk else {
            return;
        };
        let look = desk.read(cx).programs(cx);
        let read = cx.spawn(async move |this, cx| {
            let found = look.await;
            this.update(cx, |this, cx| {
                if let Some(Open::Pick { programs, .. }) = &mut this.open {
                    *programs = Some(found);
                    cx.notify();
                }
            })
            .ok();
        });
        let filter = TextField::new(Text::new(Key::GameFilter), false, window, cx);
        filter.focus(window, cx);
        let events = filter.subscribe(window, cx, |_, _, _, cx| cx.notify());
        self.open = Some(Open::Pick {
            programs: None,
            filter,
            _events: events,
            _read: read,
        });
        cx.notify();
    }

    fn name(&mut self, program: ListedProgram, window: &mut Window, cx: &mut Context<Self>) {
        let hint = Text::new(Key::GameNameFor).arg("game", program.name.clone());
        let field = TextField::new(hint, false, window, cx);
        field.set_value(program.name.clone(), window, cx);
        field.focus_all(window, cx);
        let events = field.subscribe(window, cx, |this, ev, _, cx| match ev {
            FieldEvent::Submit => this.add(cx),
            FieldEvent::Changed => this.name_problem(None, cx),
        });
        self.open = Some(Open::Name {
            program,
            field,
            problem: None,
            _events: events,
        });
        cx.notify();
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let (Some(desk), Some(Open::Name { program, field, .. })) = (&self.desk, &self.open) else {
            return;
        };
        let store = desk.read(cx).store();
        let name = field.value(cx);
        if store.add(&program.path, &name) {
            self.close(cx);
            return;
        }
        let why = if store.is_full() && !store.is_added(&program.path) {
            Key::GameListFull
        } else {
            Key::GameBadName
        };
        self.name_problem(Some(why), cx);
    }

    /// What was found, under the share switch.
    fn now(&self, cx: &App) -> Option<AnyElement> {
        let (name, text) = match self.desk.as_ref()?.read(cx).now(cx)? {
            GameNow::Off => return None,
            GameNow::ServerOff => ("game-server-off", Text::new(Key::GameServerOff)),
            GameNow::Nothing => ("game-none", Text::new(Key::GameNone)),
            GameNow::Playing(game) => (
                "game-playing",
                Text::new(Key::GameDetected).arg("game", game),
            ),
        };
        Some(named(name, note(text, cx)).into_any_element())
    }

    /// The Activity section with `share` as its switch, and Your games.
    pub(crate) fn sections(
        &mut self,
        share: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // The app may start the desk after it built this window.
        if self.desk.is_none()
            && let Some(desk) = GameDesk::get(cx)
        {
            self.changes = Some(cx.observe(&desk, |_, _, cx| cx.notify()));
            self.desk = Some(desk);
        }
        let rows: Vec<AnyElement> = std::iter::once(share).chain(self.now(cx)).collect();
        std::iter::once(section(Key::Activity, rows, cx))
            .chain(self.list(window, cx))
            .collect()
    }

    fn list(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.desk.as_ref()?.read(cx).store().clone();
        let games = store.rows();
        let mut rows = vec![note(Text::new(Key::YourGamesDesc), cx)];
        rows.extend(self.adding(cx));
        if games.is_empty() {
            rows.push(note(Text::new(Key::YourGamesEmpty), cx));
        }
        for game in games {
            rows.push(self.row(game, window, cx));
        }
        let me = cx.entity().downgrade();
        let add = Button::new("game-add", ButtonKind::Secondary, Text::new(Key::GameAdd))
            .small()
            .on_click(move |window, cx| {
                me.update(cx, |me, cx| me.pick(window, cx)).ok();
            });
        let aside = div()
            .font_weight(FontWeight::NORMAL)
            .child(named("game-add", add))
            .into_any_element();
        Some(section_with(Key::YourGames, Some(aside), rows, cx))
    }

    /// The two steps of Add a game.
    fn adding(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::of(cx);
        let title = |text: Text| {
            div()
                .text_size(t.text.sm)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_normal)
                .child(text.resolve())
        };
        let small = |text: Text| {
            div()
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(text.resolve())
        };
        let me = cx.entity().downgrade();
        let cancel = named(
            "game-cancel",
            Button::new("game-cancel", ButtonKind::Ghost, Text::new(Key::Cancel))
                .small()
                .on_click(move |_, cx| {
                    me.update(cx, |me, cx| me.close(cx)).ok();
                }),
        );
        let part = div().py(px(10.)).flex().flex_col().gap(px(8.));
        let part = match self.open.as_ref()? {
            Open::Rename { .. } => return None,
            Open::Pick {
                programs, filter, ..
            } => part
                .child(title(Text::new(Key::GamePick)))
                .child(small(Text::new(Key::GamePickDesc)))
                .child(named(
                    "game-filter",
                    filter.render_search("game-filter".into(), cx),
                ))
                .child(Self::programs(programs.as_deref(), &filter.value(cx), cx))
                .child(div().flex().child(cancel)),
            Open::Name {
                program,
                field,
                problem,
                ..
            } => {
                let me = cx.entity().downgrade();
                let add = Button::new(
                    "game-add-now",
                    ButtonKind::Primary,
                    Text::new(Key::GameAddNow),
                )
                .small()
                .on_click(move |_, cx| {
                    me.update(cx, |me, cx| me.add(cx)).ok();
                });
                part.child(title(
                    Text::new(Key::GameNameFor).arg("game", program.name.clone()),
                ))
                .child(small_path(&program.path, cx))
                .child(named("game-name", field.render("game-name".into())))
                .children(problem.map(|key| {
                    named(
                        "game-problem",
                        small(Text::new(key)).text_color(t.colors.text_danger),
                    )
                }))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(named("game-add-now", add))
                        .child(cancel),
                )
            }
        };
        Some(part.into_any_element())
    }

    fn programs(
        programs: Option<&[ListedProgram]>,
        filter: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(programs) = programs else {
            return note(Text::new(Key::GameLooking), cx);
        };
        if programs.is_empty() {
            return note(Text::new(Key::GameNoPrograms), cx);
        }
        let words = filter.trim().to_lowercase();
        let shown: Vec<&ListedProgram> = programs
            .iter()
            .filter(|p| {
                p.name.to_lowercase().contains(&words) || p.path.to_lowercase().contains(&words)
            })
            .collect();
        if shown.is_empty() {
            return note(Text::new(Key::GameNoMatch), cx);
        }
        let t = *Theme::of(cx);
        div()
            .id("game-programs")
            .max_h(px(260.))
            .overflow_y_scroll()
            .border_1()
            .border_color(t.colors.border)
            .rounded(t.radius.sm)
            .children(shown.into_iter().enumerate().map(|(i, program)| {
                let me = cx.entity().downgrade();
                let id = SharedString::from(format!("game-program-{i}"));
                let of = program.clone();
                let pick = Button::user(
                    id.clone(),
                    ButtonKind::Secondary,
                    UserText::new(program.name.clone()),
                )
                .small()
                .on_click(move |window, cx| {
                    let program = of.clone();
                    me.update(cx, |me, cx| me.name(program, window, cx)).ok();
                });
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(named(id, pick).flex_none().max_w(px(220.)))
                    .child(small_path(&program.path, cx))
            }))
            .with_bar(Bar::List)
            .into_any_element()
    }

    fn row(&mut self, row: GameRow, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        if let Some(Open::Rename {
            game,
            field,
            problem,
            ..
        }) = &self.open
            && *game == row.game
        {
            let problem = problem.map(|key| {
                let line = div().text_size(t.text.xs).text_color(c.text_danger);
                named("game-problem", line.child(Text::new(key).resolve()))
            });
            return div()
                .py(px(8.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(named("game-rename", field.render("game-rename".into())))
                .children(problem)
                .child(
                    div()
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(Text::new(Key::GameNameHint).resolve()),
                )
                .into_any_element();
        }
        let id = |what: &str| SharedString::from(format!("game-{what}-{}", row.game));
        let about = if row.shown != row.game {
            Some(Text::new(Key::GameDetectedAs).arg("game", row.game.clone()))
        } else {
            row.path.as_ref().map(|_| Text::new(Key::GameAddedByYou))
        };
        let focus = self
            .switches
            .entry(row.game.clone())
            .or_insert_with(|| std::array::from_fn(|_| cx.focus_handle().tab_stop(true)))
            .clone();
        let of = row.game.clone();
        let show: SetSwitch<Self> = Rc::new(move |this, on, cx| {
            if let Some(desk) = &this.desk {
                desk.read(cx).store().set_hidden(&of, !on);
                cx.notify();
            }
        });
        let name = format!("game-{}", row.game);
        let show = on_off(&name, &focus, !row.hidden, true, show, window, cx);
        let (of, me) = (row.clone(), cx.entity().downgrade());
        let rename = Button::icon(
            id("rename"),
            IconName::Pencil,
            Text::new(Key::GameRename).arg("game", row.shown.clone()),
        )
        .small()
        .on_click(move |window, cx| {
            me.update(cx, |me, cx| me.rename(&of, window, cx)).ok();
        });
        let remove = row.path.clone().map(|path| {
            let desk = self.desk.clone();
            let label = Text::new(Key::GameRemove).arg("game", row.shown.clone());
            let remove = Button::icon(id("remove"), IconName::Trash, label)
                .small()
                .on_click(move |_, cx| {
                    if let Some(desk) = &desk {
                        desk.read(cx).store().remove(&path);
                    }
                });
            named(id("remove"), remove)
        });
        div()
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(t.text.sm)
                            .text_color(c.text_normal)
                            .child(row.shown.clone()),
                    )
                    .children(about.map(|about| {
                        div()
                            .truncate()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(about.resolve())
                    })),
            )
            .child(named(id("rename"), rename))
            .children(remove)
            .child(
                div()
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::GameShow).resolve()),
            )
            .child(show)
            .into_any_element()
    }
}

fn small_path(path: &str, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(SharedString::from(path.to_owned()))
}

impl SettingsWindow {
    /// The page's part about games; nothing where none can be found.
    pub(crate) fn games_sections(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !SEES_GAMES {
            return Vec::new();
        }
        let share = SHARE.row(self.switch(SHARE.key, window, cx), cx);
        self.your_games
            .update(cx, |games, cx| games.sections(share, window, cx))
    }
}
