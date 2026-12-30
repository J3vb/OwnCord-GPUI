//! Advanced > Activity (UI-128, UI-235): what this computer shares with others
//! while it runs, in one card as in the current client. The game and the song
//! each have a switch with what was found under it, and a list of what was seen
//! here with a switch for each.

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::games::SEES_GAMES;
use owncord_services::Now;
use owncord_ui::components::setting_row;
use owncord_ui::kit::tooltip;
use owncord_ui::{Key, Text, Theme};

use crate::controls::{SetSwitch, on_off};
use crate::narrow::narrow;
use crate::pages::{Setting, section};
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

/// The share row of a [`Setting`], with what others see now under its text.
fn share_row(
    setting: Setting,
    now: Option<AnyElement>,
    control: AnyElement,
    cx: &App,
) -> AnyElement {
    let about = setting.note.map(|key| marked(Text::new(key).resolve(), cx));
    let about = div().children(about).children(now);
    let label = marked(Text::new(setting.label).resolve(), cx);
    setting_row(
        label,
        Some(about.into_any_element()),
        control,
        narrow(cx),
        cx,
    )
}

/// A list of what was seen: its title, what it is, then its `rows`, or the
/// text `empty` with none, and what comes `after` them.
pub(crate) fn seen_list(
    [title, about, empty]: [Key; 3],
    rows: Vec<AnyElement>,
    after: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> AnyElement {
    let text = |key| marked(Text::new(key).resolve(), cx);
    let empty = rows.is_empty().then(|| div().child(text(empty)));
    let about = div().child(text(about)).children(empty);
    let head = setting_row(
        text(title),
        Some(about.into_any_element()),
        div(),
        false,
        cx,
    );
    let border = Theme::of(cx).colors.border;
    let rows = rows.into_iter().enumerate().map(|(at, row)| {
        let row = div().child(row);
        row.when(at > 0, |d| d.border_t_1().border_color(border))
    });
    let list = div().child(head).children(rows).children(after);
    list.into_any_element()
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
    let text = marked(text.resolve(), cx);
    Some(named(format!("{what}-{state}"), text).into_any_element())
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

/// Something seen on this computer, and whether others may see it.
pub(crate) struct ShownRow {
    /// Its switch is `settings-<name>`.
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) about: Option<Text>,
    pub(crate) shown: bool,
    /// What else can be done with it, left and right of the switch.
    pub(crate) buttons: [Option<gpui::Div>; 2],
}

impl ShownRow {
    /// The row, whose switch does `set`.
    pub(crate) fn draw<T: 'static>(self, set: SetSwitch<T>, cx: &mut Context<T>) -> AnyElement {
        let [before, after] = self.buttons;
        let show = div()
            .id(SharedString::from(format!("show-{}", self.name)))
            .tooltip(tooltip(Text::new(Key::GameShow).resolve()))
            .child(on_off(&self.name, self.shown, true, set, cx));
        let controls = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(before)
            .child(show)
            .children(after);
        let line = |text: SharedString| div().truncate().child(text);
        let about = (self.about).map(|about| line(about.resolve()).into_any_element());
        setting_row(line(self.title.into()), about, controls, false, cx)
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
    pub(crate) fn activity_section(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !SEES_GAMES {
            return None;
        }
        let (game_now, games) =
            (self.activity.games).update(cx, |games, cx| games.parts(window, cx));
        let (song_now, players) =
            (self.activity.players).update(cx, |players, cx| players.parts(cx));
        let game = self.switch(your_games::SHARE.key, window, cx);
        let song = self.switch(your_players::SHARE.key, window, cx);
        let rows = std::iter::once(share_row(your_games::SHARE, game_now, game, cx))
            .chain(games)
            .chain([share_row(your_players::SHARE, song_now, song, cx)])
            .chain(players);
        Some(section(Key::Activity, rows, cx))
    }
}
