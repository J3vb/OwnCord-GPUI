//! Notifications settings, the parts about one server (D-232, UI-37): its
//! level, and the lists of muted channels and of channels with a level of
//! their own, each with a way back. Mutes and levels are set on a channel's
//! row, so this is where someone finds what they silenced long ago.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/settings/NotificationsLists.ts` and
//! `NotificationsTab.ts`.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use owncord_client::notify::Level;
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::kit::{Button, ButtonKind, MenuItem};
use owncord_ui::text::UserText;
use owncord_ui::{Key, Text, Theme, streamer};
use owncord_viewmodel::{ViewModels, title_of};

use crate::notifications::NotificationsPage;
use crate::pages::{row, section};

/// The label of `level`.
pub fn level_label(level: Level) -> Key {
    match level {
        Level::All => Key::NotifyLevelAll,
        Level::Mentions => Key::NotifyLevelMentions,
        Level::Nothing => Key::NotifyLevelNothing,
    }
}

/// Which list a row is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum List {
    /// Muted channels.
    Muted,
    /// Channels with their own level.
    Levels,
}

/// One channel in a list.
struct ListRow {
    channel: ChannelId,
    name: SharedString,
    /// When the mute ends, or the level.
    detail: Option<SharedString>,
    /// Its button.
    focus: FocusHandle,
}

/// Both lists, for the server on screen.
pub(crate) struct Lists {
    muted: Vec<ListRow>,
    levels: Vec<ListRow>,
    /// Takes the focus when the last button of a list goes.
    focus: FocusHandle,
}

impl Lists {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            muted: Vec::new(),
            levels: Vec::new(),
            focus: cx.focus_handle(),
        }
    }

    fn of(&self, list: List) -> &[ListRow] {
        match list {
            List::Muted => &self.muted,
            List::Levels => &self.levels,
        }
    }
}

/// The server on screen: its key, its name for a text and its session.
struct Server {
    key: Arc<str>,
    name: SharedString,
    session: SessionId,
}

fn server(models: &ViewModels, cx: &App) -> Option<Server> {
    let entry = models.servers.read(cx).active()?;
    Some(Server {
        key: Arc::clone(&entry.key),
        name: owncord_ui::streamer::server_text(&entry.key, &entry.name, cx),
        session: entry.session?,
    })
}

/// The best name for `channel`. A mute can outlive its channel (deleted, or
/// a group left): it is still listed, so the user can clear it.
fn channel_name(
    models: &ViewModels,
    session: SessionId,
    channel: ChannelId,
    cx: &App,
) -> SharedString {
    if let Some(c) = models.channel(session, channel) {
        return format!("#{}", c.name).into();
    }
    if let Some(dm) = models.direct.read(cx).entry(session, channel) {
        return format!("@{}", dm.title).into();
    }
    Text::new(Key::NotifyUnknownChannel)
        .arg("id", channel.get().to_string())
        .resolve()
}

/// "Until 15:30", with the date when that is not today.
fn until(models: &ViewModels, end: i64, cx: &App) -> Option<SharedString> {
    let (time, date) = models.times.read(cx).time_and_day(end, models.tz())?;
    Some(match date {
        None => Text::new(Key::NotifyMutedUntil).arg("time", time).resolve(),
        Some(date) => Text::new(Key::NotifyMutedUntilDate)
            .arg("date", date)
            .arg("time", time)
            .resolve(),
    })
}

/// Where the focus goes when the focused row of `before` is not in `after`:
/// to the row that takes its place, or the last one left.
fn hand_on(before: &[ListRow], after: &[ListRow], at: usize) -> Option<FocusHandle> {
    let still = |r: &&ListRow| after.iter().any(|a| a.channel == r.channel);
    let next = before
        .get(at + 1..)
        .and_then(|rest| rest.iter().find(still));
    next.or_else(|| before.get(..at)?.iter().rev().find(still))
        .map(|r| r.focus.clone())
}

impl NotificationsPage {
    /// Reads both lists again; a focused button whose row went hands the
    /// focus on.
    pub(crate) fn sync_lists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let models = self.models.read(cx);
        let mut muted = Vec::new();
        let mut levels = Vec::new();
        if let Some(s) = server(models, cx) {
            let choices = models.notify_levels.read(cx);
            let row = |list, channel, detail| {
                let known = self.lists.of(list).iter().find(|r| r.channel == channel);
                ListRow {
                    channel,
                    name: channel_name(models, s.session, channel, cx),
                    detail,
                    focus: known
                        .map_or_else(|| cx.focus_handle().tab_stop(true), |r| r.focus.clone()),
                }
            };
            muted = choices
                .mutes(&s.key)
                .into_iter()
                .map(|(channel, mute)| {
                    let detail = mute.until.and_then(|end| until(models, end, cx));
                    row(List::Muted, channel, detail)
                })
                .collect();
            levels = choices
                .choices()
                .channel_levels(&s.key)
                .into_iter()
                .map(|(channel, level)| {
                    let detail = Text::new(level_label(level)).resolve();
                    row(List::Levels, channel, Some(detail))
                })
                .collect();
        }
        for (before, after) in [(&self.lists.muted, &muted), (&self.lists.levels, &levels)] {
            let at = before.iter().position(|r| r.focus.is_focused(window));
            if let Some(at) = at
                && !after.iter().any(|a| a.channel == before[at].channel)
            {
                let to = hand_on(before, after, at).unwrap_or_else(|| self.lists.focus.clone());
                window.focus(&to, cx);
            }
        }
        self.lists.muted = muted;
        self.lists.levels = levels;
        cx.notify();
    }

    /// What the row for the server on screen follows without a level of its
    /// own.
    fn followed(&self, s: &Server, cx: &App) -> SharedString {
        let models = self.models.read(cx);
        let admin = models.policies(s.session).notification_default;
        match models.notify_levels.read(cx).admin_default(admin) {
            None => Text::new(Key::NotifyFollowGlobal),
            Some(level) => Text::new(Key::NotifyFollowServer)
                .arg("level", Text::new(level_label(level)).resolve().to_string()),
        }
        .resolve()
    }

    /// What the level control of the server on screen shows.
    #[must_use]
    pub fn server_level_shown(&self, cx: &App) -> Option<SharedString> {
        let models = self.models.read(cx);
        let s = server(models, cx)?;
        let own = models.notify_levels.read(cx).choices().server_level(&s.key);
        Some(match own {
            None => self.followed(&s, cx),
            Some(level) => Text::new(level_label(level)).resolve(),
        })
    }

    /// The level of the server on screen; `None` while signed in nowhere.
    pub(crate) fn server_level(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let models = self.models.read(cx);
        let s = server(models, cx)?;
        let shown = self.server_level_shown(cx)?;
        let follow = self.followed(&s, cx);
        let entity = models.notify_levels.clone();
        let pick = |level: Option<Level>| {
            let (entity, key) = (entity.clone(), Arc::clone(&s.key));
            move |_: &mut Window, cx: &mut App| {
                entity.update(cx, |l, cx| l.set_server_level(&key, level, cx));
            }
        };
        let mut items = vec![MenuItem::user(UserText::new(follow), pick(None))];
        items.extend(
            Level::CHOICES
                .into_iter()
                .map(|l| MenuItem::new(Text::new(level_label(l)), pick(Some(l)))),
        );
        let id = "settings-server-level";
        let control = div()
            .debug_selector(move || id.into())
            .max_w(px(320.))
            .child(
                Button::user(id, ButtonKind::Secondary, UserText::new(shown))
                    .caret()
                    .with_menu(items),
            );
        let label = Text::new(Key::SettingsServerLevel)
            .arg("server", s.name)
            .resolve();
        let desc = Text::new(Key::SettingsServerLevelDesc).resolve();
        Some(row(label, Some(desc), control, cx))
    }

    /// The CHANNELS section; `None` while signed in nowhere.
    pub(crate) fn channels(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = server(self.models.read(cx), cx)?.key;
        let muted = self.list(List::Muted, &key, cx);
        let levels = self.list(List::Levels, &key, cx);
        let rows = section(Key::SettingsChannelsHeading, [muted, levels], cx);
        Some(
            div()
                .track_focus(&self.lists.focus)
                .child(rows)
                .into_any_element(),
        )
    }

    fn list(&self, list: List, server: &Arc<str>, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (title, desc, empty) = match list {
            List::Muted => (
                Key::SettingsMutedChannels,
                Key::SettingsMutedChannelsDesc,
                Key::SettingsMutedChannelsEmpty,
            ),
            List::Levels => (
                Key::SettingsChannelLevels,
                Key::SettingsChannelLevelsDesc,
                Key::SettingsChannelLevelsEmpty,
            ),
        };
        let rows = self.lists.of(list);
        let line = |r: &ListRow| {
            let channel = r.channel;
            let (id, label) = match list {
                List::Muted => ("settings-unmute", Key::SettingsUnmute),
                List::Levels => ("settings-level-reset", Key::SettingsLevelReset),
            };
            let id = SharedString::from(format!("{id}-{}", channel.get()));
            let sel = id.to_string();
            let entity = self.models.read(cx).notify_levels.clone();
            let server = Arc::clone(server);
            let button = Button::new(id, ButtonKind::Secondary, Text::new(label))
                .track_focus(&r.focus)
                .on_click(move |_, cx| {
                    entity.update(cx, |l, cx| match list {
                        List::Muted => l.unmute(&server, channel, cx),
                        List::Levels => l.set_channel_level(&server, channel, None, cx),
                    });
                });
            div()
                .min_h(px(42.))
                .py(px(6.))
                .flex()
                .items_center()
                .gap(px(12.))
                .text_size(t.text.sm)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(c.text_normal)
                        .child(UserText::new(r.name.clone()).0),
                )
                .children(
                    r.detail
                        .clone()
                        .map(|d| div().flex_none().text_color(c.text_muted).child(d)),
                )
                .child(div().debug_selector(move || sel.clone()).child(button))
        };
        div()
            .child(row(
                Text::new(title).resolve(),
                Some(Text::new(desc).resolve()),
                div(),
                cx,
            ))
            .children(rows.is_empty().then(|| {
                div()
                    .pb(px(10.))
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(Text::new(empty).resolve())
            }))
            .children(rows.iter().map(line))
            .into_any_element()
    }

    /// The channel whose button has the keyboard focus (tests).
    #[must_use]
    pub fn focused_row(&self, window: &Window) -> Option<ChannelId> {
        let mut rows = self.lists.muted.iter().chain(&self.lists.levels);
        rows.find(|r| r.focus.is_focused(window)).map(|r| r.channel)
    }

    /// The channels listed now, with the text beside each (tests).
    #[must_use]
    pub fn listed(&self) -> [Vec<(String, Option<String>)>; 2] {
        [List::Muted, List::Levels].map(|list| {
            self.lists
                .of(list)
                .iter()
                .map(|r| {
                    (
                        r.name.to_string(),
                        r.detail.as_ref().map(ToString::to_string),
                    )
                })
                .collect()
        })
    }
}
