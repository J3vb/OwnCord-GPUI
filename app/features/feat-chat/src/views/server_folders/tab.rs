//! The tab of a folder (`docs/design/UI-155.md`): a folder in its colour,
//! the name, how many servers it holds and the marks of those servers. The
//! look is J3vb/OwnCord's `folderTab` (AGPL-3.0,
//! `Client/src/features/server-rail/serverTabsRenderer.ts`).

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Div, ElementId, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::kit::{IconName, context_menu, icon, mention_pill};
use owncord_ui::theme::folder_color;
use owncord_ui::{AwaySign, Button, Ground, Theme, away_mark, name_tooltip, unread_mark};
use owncord_viewmodel::{FolderSlot, ServerEntry, TabItem};

use super::{all_mentions, folder_list, folder_menu, folder_name, movable};
use crate::views::chrome::server_tabs::{TAB_GAP, TAB_H, tab_look};
use crate::views::server_away;
use crate::views::shell::ServerShell;

/// The folder's glyph and the arrow at the end.
const GLYPH: f32 = 14.;
const ARROW: f32 = 12.;
/// A digit of the count, at its text size.
const DIGIT: f32 = 7.5;

/// How a folder's tab is drawn now.
pub(in crate::views) struct FolderLook {
    pub width: f32,
    pub active: Option<usize>,
    /// Its name does not show whole.
    pub cut: bool,
}

/// What the tab of the folder `id` is called among those of the keyboard.
pub(in crate::views) fn folder_row(id: u32) -> ElementId {
    ("server-folder-button", u64::from(id)).into()
}

/// How wide what stands beside the name of `folder` is, with its gaps.
pub(in crate::views) fn folder_extra(folder: &FolderSlot) -> f32 {
    let digits = folder.servers.len().to_string().len() as f32;
    GLYPH + digits * DIGIT + ARROW + 3. * TAB_GAP
}

/// A filled folder in `color`.
fn glyph(color: Hsla) -> Div {
    let part = |d: Div| d.absolute().rounded(px(1.5)).bg(color);
    div()
        .flex_none()
        .relative()
        .size(px(GLYPH))
        .child(part(div()).left(px(1.)).top(px(2.)).w(px(6.)).h(px(5.)))
        .child(part(div()).left(px(1.)).top(px(3.5)).w(px(12.)).h(px(8.5)))
}

/// The one sign that stands for all `inside`: what needs the user wins.
fn away_of(
    inside: &[&ServerEntry],
    look: &FolderLook,
    entries: &[ServerEntry],
) -> Option<AwaySign> {
    let shown = look.active.and_then(|a| entries.get(a)).map(|e| &e.key);
    let signs = inside.iter().filter_map(|e| server_away::sign(e, shown));
    signs.max_by_key(|s| *s == AwaySign::NeedsUser)
}

/// The glyph with the marks of the servers in the folder.
fn marked_glyph(
    folder: &FolderSlot,
    inside: &[&ServerEntry],
    away: Option<AwaySign>,
    ground: &Ground,
    cx: &App,
) -> Div {
    let quiet = all_mentions(inside.iter().map(|e| e.mentions)) == 0;
    let unread = quiet && inside.iter().any(|e| e.unread);
    let id = folder.id;
    let color = Theme::of(cx).colors.sign(folder_color(folder.color));
    glyph(color)
        .when(unread, |d| d.child(unread_mark(ground, cx)))
        .children(away.map(|sign| {
            away_mark(sign, GLYPH, ground, cx)
                .debug_selector(move || format!("server-folder-{id}-away"))
        }))
}

/// The tab of a folder: a click lists its servers, a right click its menu.
pub(in crate::views) fn folder_tab(
    shell: &ServerShell,
    folder: &FolderSlot,
    look: &FolderLook,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let entries = shell.models.read(cx).servers.read(cx).entries().to_vec();
    let inside: Vec<&ServerEntry> = (folder.servers.iter())
        .filter_map(|i| entries.get(*i))
        .collect();
    let active = look.active.is_some_and(|a| folder.servers.contains(&a));
    let mentions = all_mentions(inside.iter().map(|e| e.mentions));
    let name = folder_name(folder);
    let id = folder.id;
    let group = SharedString::from(format!("server-folder-{id}"));
    let ground = Ground::new(if active {
        c.bg_secondary
    } else {
        c.bg_tertiary
    });
    let ground = ground.hover(group.clone(), c.bg_hover);
    let away = away_of(&inside, look, &entries);
    let content = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(TAB_GAP))
        .child(marked_glyph(folder, &inside, away, &ground, cx))
        .child(div().flex_1().min_w_0().truncate().child(name.clone()))
        .child(
            div()
                .flex_none()
                .text_size(t.text.xs)
                .font_weight(gpui::FontWeight::NORMAL)
                .text_color(c.text_muted)
                .child(inside.len().to_string()),
        )
        .when(mentions > 0, |d| d.child(mention_pill(mentions, cx)))
        .child(
            icon(IconName::ChevronDown)
                .size(px(ARROW))
                .text_color(c.text_muted),
        );
    let (models, chat, me) = (
        shell.models.clone(),
        Rc::clone(&shell.chat),
        cx.entity().downgrade(),
    );
    let (list_models, list_me) = (models.clone(), me.clone());
    let button = Button::filled_by(folder_row(id), px(TAB_H), t.radius.sm, content);
    let button = (shell.server_tabs.row(folder_row(id), cx).on_button(button))
        .with_menu_from(move |cx| folder_list(&list_models, &list_me, id, cx));
    let tab = div()
        .id(("server-folder", u64::from(id)))
        .debug_selector(move || format!("server-folder-{id}"))
        .top_bar_control()
        .group(group)
        .w(px(look.width))
        .child(button);
    let tab =
        tab_look(tab, active, &t).when(look.cut, |d| d.tooltip(name_tooltip(name.clone(), None)));
    let first = inside.first().map_or_else(SharedString::default, |e| {
        SharedString::from(e.key.to_string())
    });
    let tab = movable(tab, TabItem::Folder(id), first, name, shell, cx);
    context_menu(tab, move |cx| folder_menu(&models, &chat, &me, id, cx)).into_any_element()
}
