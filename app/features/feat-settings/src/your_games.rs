//! Advanced > Activity (UI-128): sharing the running game, and the games of
//! this computer, each to rename, hide or (one the user added) remove. Rules
//! and wording as the current client's (J3vb/OwnCord
//! `Client/src/features/settings/GameActivityGames.ts`).

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, ScrollHandle, SharedString, Styled as _, Subscription, Task, Window, div,
    px,
};
use owncord_client::games::{GameRow, ListedProgram};
use owncord_client::settings::registry;
use owncord_services::GameDesk;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, CappedRows, FieldEvent, Key, Text, TextField, Theme};

use crate::activity::{ShownRow, list_head, now_note, take_up};
use crate::controls::SetSwitch;
use crate::pages::Setting;
use crate::search::marked;
use rename_form::rename_form;

mod programs;
mod rename_form;

/// `control` under the name `id` in the tests' picture of the window.
pub(crate) fn named(id: impl Into<String>, control: impl gpui::IntoElement) -> gpui::Div {
    let id = id.into();
    div().debug_selector(move || id.clone()).child(control)
}

/// Sharing the game.
pub(crate) const SHARE: Setting =
    Setting::noted(registry::SHARE_GAME, Key::ShareGame, Key::ShareGameDesc);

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
        /// Those of them in the list, by their place.
        drawn: CappedRows<usize>,
        scroll: ScrollHandle,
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
            drawn: CappedRows::default(),
            scroll: ScrollHandle::new(),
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

    /// What was found, for under the share switch, and the rows of the list.
    pub(crate) fn parts(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        take_up(&mut self.desk, &mut self.changes, GameDesk::get, cx);
        (self.now(cx), self.list(window, cx))
    }

    fn now(&self, cx: &App) -> Option<AnyElement> {
        let now = self.desk.as_ref()?.read(cx).now(cx)?;
        let now = now.map(|game| Text::new(Key::GameDetected).arg("game", game));
        now_note("game", now, Key::GameNone, Key::GameServerOff, cx)
    }

    fn list(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(desk) = &self.desk else {
            return Vec::new();
        };
        let games = desk.read(cx).store().rows();
        let empty = games.is_empty().then_some(Key::YourGamesEmpty);
        let mut rows = vec![list_head(Key::YourGames, Key::YourGamesDesc, empty, cx)];
        rows.extend(games.into_iter().map(|game| self.row(game, cx)));
        let me = cx.entity().downgrade();
        let button = Button::new("game-add", ButtonKind::Secondary, Text::new(Key::GameAdd))
            .small()
            .on_click(move |window, cx| {
                me.update(cx, |me, cx| me.pick(window, cx)).ok();
            });
        let add = div().py(px(8.)).flex().justify_end();
        rows.push(add.child(named("game-add", button)).into_any_element());
        rows.extend(self.adding(window, cx));
        rows
    }

    /// The two steps of Add a game.
    fn adding(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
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
            Open::Pick { filter, .. } => part
                .child(title(Text::new(Key::GamePick)))
                .child(small(Text::new(Key::GamePickDesc)))
                .child(named(
                    "game-filter",
                    filter.render_search("game-filter".into(), cx),
                ))
                .children(self.programs(window, cx))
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

    fn row(&mut self, row: GameRow, cx: &mut Context<Self>) -> AnyElement {
        if let Some(Open::Rename {
            game,
            field,
            problem,
            ..
        }) = &self.open
            && *game == row.game
        {
            return rename_form(field, *problem, cx);
        }
        let id = |what: &str| SharedString::from(format!("game-{what}-{}", row.game));
        let about = if row.shown != row.game {
            Some(Text::new(Key::GameDetectedAs).arg("game", row.game.clone()))
        } else {
            row.path.as_ref().map(|_| Text::new(Key::GameAddedByYou))
        };
        let of = row.game.clone();
        let show: SetSwitch<Self> = Rc::new(move |this, on, cx| {
            if let Some(desk) = &this.desk {
                desk.read(cx).store().set_hidden(&of, !on);
                cx.notify();
            }
        });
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
        let row = ShownRow {
            name: format!("game-{}", row.game),
            about,
            shown: !row.hidden,
            buttons: [Some(named(id("rename"), rename)), remove],
            title: row.shown,
        };
        row.draw(show, cx)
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
