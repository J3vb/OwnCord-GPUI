//! The small server icons on a folder's tab, and the room they take.

use std::sync::Arc;

use gpui::{
    App, Div, InteractiveElement as _, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::{
    AwaySign, Ground, ServerFace, ServerIcon, away_mark, dimmed, streamer, unread_mark,
};
use owncord_viewmodel::{FolderSlot, ServerEntry};

use super::{FolderLook, all_mentions};
use crate::views::server_away;
use crate::views::tabs::TabMode;

/// The icons of a folder's tab: how many show, and how large.
const FOLDER_ICONS: usize = 2;
const FOLDER_ICON: f32 = 16.;
const FOLDER_ICON_GAP: f32 = 2.;
/// The gap after an icon with a sign on its corner.
const FOLDER_SIGN_GAP: f32 = 6.;
/// The arrow at the end of a folder's tab, with the gap before it.
const FOLDER_ARROW: f32 = 14. + 8.;

/// The gap between the icons of `folder`: wider where the sign on the first
/// needs room. `shown` is the server on screen.
fn icon_gap(folder: &FolderSlot, entries: &[ServerEntry], shown: Option<&Arc<str>>) -> f32 {
    let first = folder.servers.first().and_then(|i| entries.get(*i));
    if first.is_some_and(|e| server_away::sign(e, shown).is_some()) {
        FOLDER_SIGN_GAP
    } else {
        FOLDER_ICON_GAP
    }
}

/// How much wider the tab of `folder` is than its name and count, without the
/// padding a tab has.
pub(in crate::views) fn folder_extra(
    folder: &FolderSlot,
    entries: &[ServerEntry],
    shown: Option<&Arc<str>>,
) -> f32 {
    let icons = if folder.servers.len() > 1 {
        2. * FOLDER_ICON + icon_gap(folder, entries, shown)
    } else {
        FOLDER_ICON
    };
    icons + FOLDER_ARROW
}

pub(super) fn faces(
    folder: &FolderSlot,
    entries: &[ServerEntry],
    look: &FolderLook,
    ground: &Ground,
    cx: &App,
) -> Div {
    let inside: Vec<&ServerEntry> = (folder.servers.iter())
        .filter_map(|i| entries.get(*i))
        .collect();
    let mentions = all_mentions(inside.iter().map(|e| e.mentions));
    let unread = mentions == 0 && inside.iter().any(|e| e.unread);
    let size = if look.mode == TabMode::Full || inside.len() < 2 {
        FOLDER_ICON
    } else {
        // Two of them in the room of one icon.
        9.
    };
    let id = folder.id;
    let shown = look.active.and_then(|a| entries.get(a)).map(|e| &e.key);
    let small = size < FOLDER_ICON;
    let shows = (inside.iter().take(FOLDER_ICONS)).map(|e| (*e, server_away::sign(e, shown)));
    // Icons this small have one sign together; the key needs the user.
    let both = (shows.clone().filter_map(|(_, sign)| sign).filter(|_| small))
        .max_by_key(|s| *s == AwaySign::NeedsUser);
    let icons = shows.map(|(e, away)| {
        let key = e.key.to_string();
        let name = streamer::server_text(&e.key, &e.name, cx);
        if small {
            return dimmed(ServerIcon::new(key, name, px(size)), away.is_some());
        }
        let face = ServerFace {
            key: key.into(),
            name,
            size,
            unread: false,
            away,
        };
        face.draw(ground, cx)
    });
    div()
        .flex_none()
        .relative()
        .flex()
        .gap(px(icon_gap(folder, entries, shown)))
        .children(icons)
        .when(unread, |d| d.child(unread_mark(ground, cx)))
        .children(both.map(|sign| {
            away_mark(sign, FOLDER_ICON, ground, cx)
                .debug_selector(move || format!("server-folder-{id}-away"))
        }))
}
