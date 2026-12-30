//! Which panel has the tiles, who is wanted in them, and what of the call
//! before does not go along.

use std::time::Duration;

use gpui::{App, Entity, TestAppContext};
use owncord_client::types::{ChannelId, SessionId};

use super::DmPane;
use crate::fixtures::{self, LOUNGE};
use crate::{CallGrid, Navigator, SettingsTab, ViewModels};

const DM: i64 = 100;
const GROUP: i64 = 101;

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

struct Rig<'a> {
    models: Entity<ViewModels>,
    cx: &'a mut TestAppContext,
}

impl<'a> Rig<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        let models = cx.update(|cx| {
            let m = fixtures::models(cx);
            fixtures::load(&m, session(), 12, cx);
            m
        });
        let mut rig = Self { models, cx };
        rig.group_of(&[2, 3]);
        rig
    }

    fn with<T>(&mut self, f: impl FnOnce(&Entity<ViewModels>, &mut App) -> T) -> T {
        let models = self.models.clone();
        self.cx.update(|cx| f(&models, cx))
    }

    /// The DM with 2, and a group with `people`.
    fn group_of(&mut self, people: &[i64]) {
        let dms = vec![
            fixtures::dm(DM, "ann", 2, "hello"),
            fixtures::group(GROUP, "Crew", Some(2), people, "hi"),
        ];
        self.with(|m, cx| fixtures::set_dms(m, session(), dms, cx));
    }

    /// The user is in the call of `channel` with `others`.
    fn in_call(&mut self, channel: i64, others: &[i64]) {
        let people: Vec<i64> = [1].iter().chain(others).copied().collect();
        self.with(|m, cx| {
            fixtures::set_voice(m, session(), channel, &people, cx);
            fixtures::call_in(m, session(), channel, Duration::ZERO, cx);
        });
    }

    fn navigate(&mut self, f: impl FnOnce(&mut Navigator)) {
        self.with(|m, cx| {
            let navigator = m.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                f(n);
                cx.notify();
            });
        });
    }

    fn grid<T>(&mut self, f: impl FnOnce(&mut CallGrid) -> T) -> T {
        self.with(|m, cx| {
            let grid = m.read(cx).call_grid.clone();
            grid.update(cx, |g, _| f(g))
        })
    }

    fn pane(&mut self) -> Option<DmPane> {
        self.with(|m, cx| m.read(cx).dm_tiles(cx))
    }

    /// The tiles without a video, by user.
    fn tiles(&mut self) -> Vec<i64> {
        self.grid(|g| g.without_video().map(|p| p.user.get()).collect())
    }
}

#[gpui::test]
fn one_panel_has_the_tiles_while_it_is_on_the_screen(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    r.with(|m, cx| {
        let dms = vec![fixtures::dm(LOUNGE, "ann", 2, "hello")];
        fixtures::set_dms(m, session(), dms, cx);
        fixtures::lounge(m, session(), 2, &[], &[], cx);
        fixtures::call(m, session(), Duration::ZERO, cx);
    });
    r.navigate(|n| {
        n.open_channel(session(), ch(LOUNGE));
    });
    assert_eq!(r.pane(), None, "nobody shows a video");
    r.with(|m, cx| fixtures::lounge(m, session(), 2, &[2], &[], cx));
    assert_eq!(r.pane(), Some(DmPane::Main));
    assert!(!r.with(|m, cx| m.read(cx).call_open(cx)), "no call view");
    r.grid(|g| g.set_folded(true));
    assert_eq!(r.pane(), None);
    r.navigate(|n| {
        n.open_channel(session(), ch(1));
    });
    assert_eq!(r.pane(), None);
    // The popup's has no fold.
    r.navigate(|n| {
        n.open_dm_popup(ch(LOUNGE));
    });
    assert_eq!(r.pane(), Some(DmPane::Popup));
    r.navigate(|n| {
        n.open_settings(SettingsTab::Account);
    });
    assert_eq!(r.pane(), None, "the settings cover it");
    r.navigate(|n| {
        n.close_settings();
        n.open_server(SessionId::new(2).unwrap());
    });
    assert_eq!(r.pane(), None, "another server is on the screen");
}

/// The mini player stands in for a folded panel; its way back opens the panel.
#[gpui::test]
fn the_way_back_to_a_call_opens_its_folded_panel(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    r.with(|m, cx| {
        let dms = vec![fixtures::dm(LOUNGE, "ann", 2, "hello")];
        fixtures::set_dms(m, session(), dms, cx);
        fixtures::lounge(m, session(), 2, &[2], &[], cx);
        fixtures::call(m, session(), Duration::ZERO, cx);
    });
    for from in [LOUNGE, 1] {
        r.navigate(|n| {
            n.open_channel(session(), ch(from));
        });
        r.grid(|g| g.set_folded(true));
        assert_eq!(r.pane(), None);
        r.with(|m, cx| m.update(cx, |m, cx| m.open_call(cx)));
        assert_eq!(r.pane(), Some(DmPane::Main), "from {from}");
    }
}

/// Edge case: the user hid the call or moved it to its own window, and takes
/// another call without leaving that one first.
#[gpui::test]
fn how_the_call_before_was_shown_does_not_go_along(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    let voice = |r: &mut Rig| {
        r.navigate(|n| {
            n.open_channel(session(), ch(LOUNGE));
        });
        r.in_call(LOUNGE, &[2]);
    };
    voice(&mut r);
    r.with(|m, cx| m.update(cx, |m, cx| m.close_call(cx)));
    assert!(r.grid(|g| g.closed()));
    r.in_call(DM, &[2]);
    assert!(!r.grid(|g| g.closed()));

    voice(&mut r);
    r.with(|m, cx| m.update(cx, |m, cx| m.pop_out_call(true, cx)));
    assert!(r.grid(|g| g.out()));
    r.in_call(DM, &[2]);
    assert!(!r.grid(|g| g.out()), "a DM's call is in its panel");
}

/// Edge case: somebody joins or leaves the group during its call.
#[gpui::test]
fn the_tiles_follow_who_is_in_the_group(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    r.in_call(GROUP, &[2]);
    assert_eq!(r.tiles(), [1, 2, 3]);
    r.group_of(&[2, 3, 4]);
    assert_eq!(r.tiles(), [1, 2, 3, 4]);
    r.group_of(&[2]);
    assert_eq!(r.tiles(), [1, 2]);
}
