//! What the game ([`crate::games`]) and the song ([`crate::music`]) have in
//! common: something that runs on this computer is looked for now and then
//! while the user shares it and a server that is connected shows it, and off
//! means that nothing is looked at.

use std::sync::Arc;

use gpui::{App, Context, Entity, Task};
use owncord_bridge::follow;
use owncord_client::types::ServerPolicies;
use owncord_client::{SettingGroup, SettingsStore};
use owncord_viewmodel::{ConnectionBadge, ViewModels};
use tokio::sync::watch;

/// What the settings page says about now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Now<T> {
    /// The user shares nothing, or no server is connected.
    Off,
    /// No connected server shows it.
    ServerOff,
    /// Nothing runs.
    Nothing,
    /// This, as others see it.
    Shared(T),
}

impl<T> Now<T> {
    /// The same, with what is shared made into something else.
    pub fn map<S>(self, make: impl FnOnce(T) -> S) -> Now<S> {
        match self {
            Self::Off => Now::Off,
            Self::ServerOff => Now::ServerOff,
            Self::Nothing => Now::Nothing,
            Self::Shared(shared) => Now::Shared(make(shared)),
        }
    }
}

/// Whether it is looked for, by `W`, and what was found.
pub(crate) struct Sharing<W, T> {
    settings: Arc<SettingsStore>,
    models: Entity<ViewModels>,
    /// The user's setting.
    switch: &'static str,
    /// Whether a server shows it.
    shows: fn(&ServerPolicies) -> bool,
    looking: Option<W>,
    /// What the last look found; `None` before the first.
    found: Option<Option<T>>,
}

impl<W, T: PartialEq> Sharing<W, T> {
    pub(crate) fn new(
        settings: Arc<SettingsStore>,
        models: Entity<ViewModels>,
        switch: &'static str,
        shows: fn(&ServerPolicies) -> bool,
    ) -> Self {
        Self {
            settings,
            models,
            switch,
            shows,
            looking: None,
            found: None,
        }
    }

    /// What the last look found, when it found something.
    pub(crate) fn found(&self) -> Option<&T> {
        self.found.as_ref()?.as_ref()
    }

    /// A look found `found`. Returns whether that is news.
    pub(crate) fn find(&mut self, found: Option<T>) -> bool {
        let news = self.found.as_ref() != Some(&found);
        self.found = Some(found);
        news
    }

    /// Looks with `watch` from now on.
    pub(crate) fn look(&mut self, watch: W) {
        self.looking = Some(watch);
    }

    /// Drops an answer that is still on its way: it does not know the choice
    /// the user just made. What was found stays until the next look, unless it
    /// is `hidden` now: then this returns true and it is to be taken back
    /// before anything else, for a server may refuse what comes next.
    pub(crate) fn look_anew(&mut self, hidden: impl FnOnce(&T) -> bool) -> bool {
        self.looking = None;
        let hidden = self.found().is_some_and(hidden);
        if hidden {
            self.found = Some(None);
        }
        hidden
    }

    /// Whether the looking has to start (`true`) or just ended (`false`), which
    /// drops an answer that is still on its way; `None` when it goes on as it
    /// was.
    pub(crate) fn turn(&mut self, cx: &App) -> Option<bool> {
        let on = self.is_on(cx);
        if on {
            return self.looking.is_none().then_some(true);
        }
        let (looking, found) = (self.looking.take(), self.found.take());
        (looking.is_some() || found.is_some()).then_some(false)
    }

    /// Whether the user shares it and a server shows it. An answer that comes
    /// in checks it: the word that it went off can stand behind it in line.
    pub(crate) fn is_on(&self, cx: &App) -> bool {
        self.shares() && self.servers_show(cx) == Some(true)
    }

    /// What the settings page says; `None` while the first look is under way.
    pub(crate) fn now<S>(&self, cx: &App, shown: impl FnOnce(&T) -> S) -> Option<Now<S>> {
        if self.looking.is_none() {
            let off = self.shares() && self.servers_show(cx) == Some(false);
            return Some(if off { Now::ServerOff } else { Now::Off });
        }
        let found = self.found.as_ref()?;
        Some((found.as_ref()).map_or(Now::Nothing, |found| Now::Shared(shown(found))))
    }

    fn shares(&self) -> bool {
        self.settings.bool(self.switch)
    }

    /// Whether a connected server shows it; `None` with none connected.
    fn servers_show(&self, cx: &App) -> Option<bool> {
        let models = self.models.read(cx);
        models
            .servers
            .read(cx)
            .entries()
            .iter()
            .filter(|e| e.badge == ConnectionBadge::Connected)
            .filter_map(|e| e.session)
            .map(|s| (self.shows)(&models.policies(s)))
            .reduce(|a, b| a || b)
    }
}

/// Calls `chosen` after each choice of the user (`choices`), and `turn` when
/// the settings or the servers may have turned the looking on or off. The desk
/// keeps the tasks.
pub(crate) fn follow_changes<D: 'static>(
    choices: watch::Receiver<()>,
    settings: &SettingsStore,
    models: &Entity<ViewModels>,
    chosen: fn(&mut D, &mut Context<D>),
    turn: fn(&mut D, &mut Context<D>),
    cx: &mut Context<D>,
) -> [Task<()>; 2] {
    let servers = models.read(cx).servers.clone();
    cx.observe(&servers, move |desk, _, cx| turn(desk, cx))
        .detach();
    let (first, second) = (cx.weak_entity(), cx.weak_entity());
    [
        follow(choices, cx, move |(), cx| {
            first.update(cx, chosen).ok();
        }),
        follow(settings.subscribe(SettingGroup::App), cx, move |_, cx| {
            second.update(cx, turn).ok();
        }),
    ]
}
