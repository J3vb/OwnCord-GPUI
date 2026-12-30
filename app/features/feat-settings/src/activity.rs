//! Advanced > Activity (UI-128, UI-235): what this computer shares with others
//! while it runs. The game and the song each have a switch with what was found
//! under it, and a list of what was seen here with a switch for each.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, IntoElement as _,
    ParentElement as _, Styled as _, Subscription, Window, div, px,
};
use owncord_client::games::SEES_GAMES;
use owncord_services::Now;
use owncord_ui::{Key, Text, Theme};

use crate::controls::{SetSwitch, on_off};
use crate::pages::section;
use crate::search::marked;
use crate::window::SettingsWindow;
use crate::your_games::{self, YourGames, named};
use crate::your_players::{self, YourPlayers};

/// What the page says besides its settings, for the search.
pub(crate) const TEXTS: &[Key] = if SEES_GAMES {
    &[
        Key::Activity,
        Key::YourGames,
        Key::YourGamesDesc,
        Key::YourPlayers,
        Key::YourPlayersDesc,
    ]
} else {
    &[]
};

pub(crate) fn note(text: Text, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .py(px(10.))
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(marked(text.resolve(), cx))
        .into_any_element()
}

/// The line under the switch of `what`: what others see now, `none` or that
/// the `server` shows nothing.
pub(crate) fn now_note(
    what: &str,
    now: Now<Text>,
    none: Key,
    server: Key,
    cx: &App,
) -> Option<AnyElement> {
    let (state, text) = match now {
        Now::Off => return None,
        Now::ServerOff => ("server-off", Text::new(server)),
        Now::Nothing => ("none", Text::new(none)),
        Now::Shared(text) => ("playing", text),
    };
    Some(named(format!("{what}-{state}"), note(text, cx)).into_any_element())
}

/// Holds the app's `desk` from the first time there is one: the app may start
/// it after it built this window.
pub(crate) fn take_up<D: 'static, V: 'static>(
    held: &mut Option<Entity<D>>,
    changes: &mut Option<Subscription>,
    desk: fn(&App) -> Option<Entity<D>>,
    cx: &mut Context<V>,
) {
    if held.is_none() {
        *held = desk(cx);
        let watched = held.as_ref();
        *changes = watched.map(|desk| cx.observe(desk, |_, _, cx| cx.notify()));
    }
}

/// The On and Off of each row's switch.
#[derive(Default)]
pub(crate) struct ShowSwitches(HashMap<String, [FocusHandle; 2]>);

/// Something seen on this computer, and whether others may see it.
pub(crate) struct ShownRow {
    /// Its switch is `settings-<name>-on|off`.
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) about: Option<Text>,
    pub(crate) shown: bool,
    /// What else can be done with it.
    pub(crate) buttons: Vec<gpui::Div>,
}

impl ShownRow {
    /// The row, whose switch does `set`.
    pub(crate) fn draw<T: 'static>(
        self,
        switches: &mut ShowSwitches,
        set: SetSwitch<T>,
        window: &Window,
        cx: &mut Context<T>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let focus = (switches.0.entry(self.name.clone()))
            .or_insert_with(|| std::array::from_fn(|_| cx.focus_handle().tab_stop(true)))
            .clone();
        let show = on_off(&self.name, &focus, self.shown, true, set, window, cx);
        let line = || {
            div()
                .truncate()
                .text_size(t.text.xs)
                .text_color(c.text_muted)
        };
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
                        line()
                            .text_size(t.text.sm)
                            .text_color(c.text_normal)
                            .child(self.title),
                    )
                    .children(self.about.map(|about| line().child(about.resolve()))),
            )
            .children(self.buttons)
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

/// The two lists of the page.
pub(crate) struct ActivityLists {
    games: Entity<YourGames>,
    players: Entity<YourPlayers>,
    _changes: [Subscription; 2],
}

impl ActivityLists {
    pub(crate) fn new(cx: &mut Context<SettingsWindow>) -> Self {
        let games = cx.new(|_| YourGames::new());
        let players = cx.new(|_| YourPlayers::default());
        Self {
            _changes: [
                cx.observe(&games, |_, _, cx| cx.notify()),
                cx.observe(&players, |_, _, cx| cx.notify()),
            ],
            games,
            players,
        }
    }

    /// Closes what is open in them. Returns whether something was.
    pub(crate) fn close(&self, cx: &mut App) -> bool {
        self.games.update(cx, YourGames::close)
    }
}

impl SettingsWindow {
    /// The page's part about what is shared; nothing on a system where nothing
    /// can be found.
    pub(crate) fn activity_sections(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !SEES_GAMES {
            return Vec::new();
        }
        let game = your_games::SHARE.row(self.switch(your_games::SHARE.key, window, cx), cx);
        let song = your_players::SHARE.row(self.switch(your_players::SHARE.key, window, cx), cx);
        let (game_now, games) =
            (self.activity.games).update(cx, |games, cx| games.parts(window, cx));
        let (song_now, players) =
            (self.activity.players).update(cx, |players, cx| players.parts(window, cx));
        let rows = [Some(game), game_now, Some(song), song_now];
        std::iter::once(section(Key::Activity, rows.into_iter().flatten(), cx))
            .chain(games)
            .chain(players)
            .collect()
    }
}
