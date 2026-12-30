//! The buttons that list server tabs: `+N` for those the row has no room
//! for, and Servers for all of them where a small window has no row.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::kit::{IconName, icon, mention_pill, tooltip};
use owncord_ui::{Button, Ground, Key, MenuItem, Text, Theme, UserText, name_width, unread_mark};
use owncord_viewmodel::{ServerEntry, TabSlot};

use super::server_tabs::TAB_H;
use crate::views::server_folders::{all_mentions, folder_name, server_rows, tab_slots};
use crate::views::server_menu::add_items;
use crate::views::shell::ServerShell;

/// What is behind such a button.
struct Listed {
    /// How many tabs.
    count: usize,
    items: Vec<MenuItem>,
    mentions: u32,
    /// There is something unread, and no mention.
    unread: bool,
}

/// The tabs at `places` in `slots`, a folder with its servers under it. Only
/// servers with a session can be opened from a menu.
fn listed(
    shell: &ServerShell,
    (slots, places): (&[TabSlot], Vec<usize>),
    entries: &[ServerEntry],
    cx: &App,
) -> Listed {
    let rows: Vec<(&TabSlot, Vec<MenuItem>)> = places
        .into_iter()
        .map(|at| {
            let inside = slots[at].servers().iter().map(|i| &entries[*i]);
            (&slots[at], server_rows(&shell.models, inside, cx))
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect();
    let inside: Vec<&ServerEntry> = (rows.iter().flat_map(|(slot, _)| slot.servers()))
        .filter_map(|i| entries.get(*i))
        .collect();
    let mentions = all_mentions(inside.iter().map(|e| e.mentions));
    Listed {
        count: rows.len(),
        mentions,
        unread: mentions == 0 && inside.iter().any(|e| e.unread),
        items: rows
            .into_iter()
            .flat_map(|(slot, rows)| match slot {
                TabSlot::Server(_) => rows,
                TabSlot::Folder(folder) => {
                    let name = UserText::new(folder_name(folder));
                    vec![MenuItem::user_submenu(name, rows)]
                }
            })
            .collect(),
    }
}

/// `button`, called `name` in tests, with the marks of what is behind it on
/// its corner.
fn marked(button: AnyElement, name: &'static str, listed: &Listed, cx: &App) -> Div {
    let c = Theme::of(cx).colors;
    div()
        .debug_selector(|| name.into())
        .top_bar_control()
        .relative()
        .flex_none()
        .child(button)
        .when(listed.unread, |d| {
            let mark = unread_mark(&Ground::new(c.bg_tertiary), cx)
                .top(px(1.))
                .right(px(1.));
            d.child(mark.debug_selector(move || format!("{name}-unread")))
        })
        .when(listed.mentions > 0, |d| {
            let pill = mention_pill(listed.mentions, cx);
            d.child(div().absolute().top(px(-4.)).right(px(-4.)).child(pill))
        })
}

/// The text of such a button with its arrow.
fn labelled(label: SharedString, cx: &App) -> Div {
    let c = Theme::of(cx).colors;
    div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .text_color(c.text_muted)
        .child(label)
        .child(icon(IconName::ChevronDown).size(px(10.)))
}

/// The `+N` button; `overflow` is the places in `slots` that do not show.
/// `None` when there is nothing to offer.
pub(super) fn more_tabs(
    shell: &ServerShell,
    slots: &[TabSlot],
    entries: &[ServerEntry],
    overflow: Vec<usize>,
    cx: &mut Context<ServerShell>,
) -> Option<Div> {
    let t = *Theme::of(cx);
    let mut listed = listed(shell, (slots, overflow), entries, cx);
    (listed.count > 0).then(|| {
        let count = Text::new(Key::TabsMore).arg("count", listed.count.to_string());
        let label = labelled(count.resolve(), cx).text_size(t.text.sm);
        let id = "server-tabs-more";
        let button = Button::filled_by(id, px(TAB_H), t.radius.sm, label);
        let items = std::mem::take(&mut listed.items);
        let button = shell.server_tabs.row(id, cx).on_button(button);
        let button = div().px(px(2.)).w(px(56.)).child(button.with_menu(items));
        marked(button.into_any_element(), id, &listed, cx)
    })
}

/// The Servers button of the first row, `small` without its text: every
/// tab, then what the + button offers.
pub(super) fn servers_button(
    shell: &ServerShell,
    small: bool,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> Div {
    let t = *Theme::of(cx);
    let c = t.colors;
    let slots = tab_slots(shell.models.read(cx), cx);
    let entries = shell.models.read(cx).servers.read(cx).entries().to_vec();
    let all = (0..slots.len()).collect();
    let mut marks = listed(shell, (&slots, all), &entries, cx);
    let items = std::mem::take(&mut marks.items);
    let id = "servers-button";
    let title = Text::new(Key::ServersHeading).resolve();
    let words = f32::from(name_width(
        &title,
        t.text.xs,
        window.text_style().font_weight,
        window,
    ));
    let content = div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .text_size(t.text.xs)
        .child(
            icon(IconName::Server)
                .size(px(14.))
                .text_color(c.text_muted),
        )
        .when(!small, |d| d.child(labelled(title.clone(), cx)));
    let keys = &shell.server_tabs;
    keys.begin();
    let button = Button::filled_by(id, px(26.), t.radius.sm, content);
    let button = keys.row(id, cx).on_button(button);
    keys.end(None);
    let (models, chat) = (shell.models.clone(), Rc::clone(&shell.chat));
    let me = cx.entity().downgrade();
    let button = button.with_menu_from(move |cx| {
        let mut rows = items.clone();
        if !rows.is_empty() {
            rows.push(MenuItem::separator());
        }
        rows.extend(add_items(&models, &chat, &me, cx));
        rows
    });
    let button = div()
        .id("servers-button-box")
        .w(px(if small { 28. } else { words.ceil() + 54. }))
        .h(px(28.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border_control)
        .when(small, |d| d.tooltip(tooltip(title)))
        .child(button);
    marked(button.into_any_element(), id, &marks, cx)
}
