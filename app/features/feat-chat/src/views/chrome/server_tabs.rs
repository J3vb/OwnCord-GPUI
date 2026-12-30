//! The server tabs, the second row of the top bar (`docs/design/UI-08.md`).
//! In a small window a button in the first row lists them. The look is
//! J3vb/OwnCord's (AGPL-3.0, `Client/src/styles/app/server-tabs.css`).

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::kit::{context_menu, mention_pill};
use owncord_ui::{Ground, ServerFace, Theme, ThemeTokens, name_tooltip, name_width, streamer};
use owncord_viewmodel::{ServerEntry, TabItem, TabSlot};

use super::more_tabs::more_tabs;
use super::open_server;
use crate::views::dm_bar::width_probe;
use crate::views::server_away;
use crate::views::server_folders::{
    FolderLook, all_mentions, folder_extra, folder_name, folder_row, folder_tab, movable, tab_slots,
};
use crate::views::server_menu::{add_button, tab_items};
use crate::views::shell::ServerShell;
use crate::views::tabs::{TabRow, fit_tabs};

/// A tab's height, its widest, the space at its sides and between its parts.
pub(in crate::views) const TAB_H: f32 = 30.;
const TAB_MAX: f32 = 168.;
const TAB_PAD: f32 = 10.;
pub(in crate::views) const TAB_GAP: f32 = 6.;
const TAB_ICON: f32 = 16.;
/// The space between two tabs, and before the + button, which is `ADD` wide.
const GAP: f32 = 2.;
const ADD_GAP: f32 = 4.;
const ADD: f32 = 26.;
/// The space at the left of the row, and under the window buttons at its
/// right, where nothing stands.
const ROW_LEFT: f32 = 6.;
const ROW_RIGHT: f32 = 152.;

/// The space at the right of the row: a window with the system's own title
/// bar (Linux) has no buttons in the bar above.
fn row_right(window: &Window) -> f32 {
    let own = !cfg!(target_os = "linux")
        || matches!(
            window.window_decorations(),
            gpui::Decorations::Client { .. }
        );
    if own {
        ROW_RIGHT
    } else {
        super::top_bar::RIGHT
    }
}
/// The `+N` button: its padding, its text and its arrow.
const MORE: f32 = 58.;

/// The room the count of `mentions` takes, with its gap.
fn pill_room(mentions: u32) -> f32 {
    match mentions {
        0 => 0.,
        1..=9 => 22.,
        10..=99 => 28.,
        _ => 36.,
    }
}

/// What every tab looks like; the `active` one joins the panels below and has
/// a line on top.
pub(in crate::views) fn tab_look(
    tab: Stateful<Div>,
    active: bool,
    t: &ThemeTokens,
) -> Stateful<Div> {
    let c = t.colors;
    let high = t.adjust.high_contrast;
    let tab = tab
        .relative()
        .flex_none()
        .h(px(TAB_H))
        .max_w(px(TAB_MAX))
        .rounded_t(t.radius.sm)
        .text_size(t.text.sm);
    if !active {
        return tab
            .bg(c.bg_tertiary)
            .text_color(c.text_muted)
            .hover(move |s| s.bg(c.bg_hover));
    }
    let line = || div().absolute();
    let side = || line().top_0().bottom_0().w(px(1.)).bg(c.border);
    let top = line().top_0().left_0().right_0().h(px(2.));
    let bottom = line().bottom_0().left_0().right_0().h(px(1.));
    tab.bg(c.bg_secondary)
        .text_color(c.header_primary)
        .font_weight(FontWeight::SEMIBOLD)
        .child(side().left_0())
        .child(side().right_0())
        .child(top.bg(c.accent_text))
        .when(high, |d| d.child(bottom.bg(c.header_primary)))
}

/// Where the tabs are drawn: the servers, and which of them shows.
struct Tabs {
    entries: Vec<ServerEntry>,
    active: Option<usize>,
    shown: Option<Arc<str>>,
}

/// The tab of the server at `i`, no wider than `max`; `cut` when its name
/// does not show whole.
fn server_tab(
    shell: &ServerShell,
    tabs: &Tabs,
    i: usize,
    (max, cut): (f32, bool),
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let e = &tabs.entries[i];
    let is_active = Some(i) == tabs.active;
    let name = SharedString::from(e.name.to_string());
    let away = server_away::sign(e, tabs.shown.as_ref());
    let group = SharedString::from(format!("server-tab-{i}"));
    let ground = if is_active {
        Ground::new(c.bg_secondary)
    } else {
        Ground::new(c.bg_tertiary).hover(group.clone(), c.bg_hover)
    };
    let (models, session) = (shell.models.clone(), e.session);
    let row = shell.server_tabs.row(e.key.to_string(), cx);
    let tab = tab_look(row.on(div().id(("server-tab", i)), cx), is_active, &t)
        .debug_selector(move || format!("server-tab-{i}"))
        .top_bar_control()
        .group(group)
        .max_w(px(max))
        .px(px(TAB_PAD))
        .flex()
        .items_center()
        .gap(px(TAB_GAP))
        .cursor_pointer()
        .when_some(session.filter(|_| !is_active), |d, s| {
            d.on_click(move |_, _, cx| open_server(&models, s, cx))
        })
        .child(
            ServerFace {
                key: e.key.to_string().into(),
                name: name.clone(),
                size: TAB_ICON,
                unread: e.unread && e.mentions == 0,
                away,
            }
            .draw(&ground, cx),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(streamer::server_name(&e.key, name.clone(), cx)),
        )
        .when(e.mentions > 0, |d| d.child(mention_pill(e.mentions, cx)))
        .when(cut || away.is_some(), |d| {
            let why = away.map(|_| server_away::why(e, cx));
            let name = streamer::server_text(&e.key, &e.name, cx);
            d.tooltip(name_tooltip(name, why))
        });
    let key = SharedString::from(e.key.to_string());
    let item = TabItem::Server(Arc::clone(&e.key));
    let tab = movable(tab, item, key, name, shell, cx);
    let Some(session) = session else {
        return tab.into_any_element();
    };
    // A right click on a tab: its server's menu (UI-49).
    let me = cx.entity().downgrade();
    let (models, chat) = (shell.models.clone(), Rc::clone(&shell.chat));
    context_menu(tab, move |cx| tab_items(&models, &chat, &me, session, cx)).into_any_element()
}

/// How wide each slot's tab is, but for its widest.
fn widths(
    tabs: &Tabs,
    slots: &[TabSlot],
    active_slot: Option<usize>,
    window: &Window,
    cx: &Context<ServerShell>,
) -> Vec<f32> {
    let t = *Theme::of(cx);
    let width = |(at, slot): (usize, &TabSlot)| {
        let (name, beside) = match slot {
            TabSlot::Server(at) => {
                let name = SharedString::from(tabs.entries[*at].name.to_string());
                (name, TAB_ICON + TAB_GAP)
            }
            TabSlot::Folder(f) => (folder_name(f), folder_extra(f)),
        };
        let weight = if Some(at) == active_slot {
            FontWeight::SEMIBOLD
        } else {
            window.text_style().font_weight
        };
        let inside = slot.servers().iter().filter_map(|i| tabs.entries.get(*i));
        let mentions = all_mentions(inside.map(|e| e.mentions));
        let name = f32::from(name_width(&name, t.text.sm, weight, window)).ceil();
        beside + name + pill_room(mentions) + 2. * TAB_PAD
    };
    slots.iter().enumerate().map(width).collect()
}

/// The second row of the bar: the tabs that fit the width it had at the last
/// frame, `+N` for the others, and the + button.
pub(super) fn server_tabs(
    shell: &ServerShell,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let servers = shell.models.read(cx).servers.read(cx);
    let shown = servers.active().map(|e| Arc::clone(&e.key));
    let entries = servers.entries().to_vec();
    let active = entries.iter().position(|e| Some(&e.key) == shown.as_ref());
    let tabs = Tabs {
        entries,
        active,
        shown,
    };
    let slots = tab_slots(shell.models.read(cx), cx);
    let active_slot = active.and_then(|a| slots.iter().position(|s| s.servers().contains(&a)));
    let widths = widths(&tabs, &slots, active_slot, window, cx);
    let row = TabRow {
        pinned: active_slot,
        room: shell.tabs_width.get() - ROW_LEFT - row_right(window) - ADD - ADD_GAP,
        more: MORE,
        gap: GAP,
    };
    let limited: Vec<f32> = widths.iter().map(|w| w.min(TAB_MAX)).collect();
    let fitted = fit_tabs(&limited, &row);
    let overflow = fitted.overflow();
    // Alone and still too wide, the shown server's tab gives way.
    let alone = fitted.shown.iter().filter(|s| **s).count() == 1;
    let beside = if overflow.is_empty() { 0. } else { MORE + GAP };
    let max = match alone && row.room > 0. {
        true => TAB_MAX.min((row.room - beside).max(TAB_ICON + 2. * TAB_PAD)),
        false => TAB_MAX,
    };
    let add = add_button(shell, cx);
    shell.server_tabs.begin();
    let mut drawn = Vec::new();
    for (at, slot) in slots.iter().enumerate().filter(|(at, _)| fitted.shown[*at]) {
        let width = widths[at].min(max);
        let cut = width < widths[at];
        drawn.push(match slot {
            TabSlot::Server(i) => server_tab(shell, &tabs, *i, (max, cut), cx),
            TabSlot::Folder(folder) => {
                let look = FolderLook { width, active, cut };
                folder_tab(shell, folder, &look, cx)
            }
        });
    }
    let more = more_tabs(shell, &slots, &tabs.entries, overflow, cx);
    let current = active_slot.map(|at| match &slots[at] {
        TabSlot::Server(i) => tabs.entries[*i].key.to_string().into(),
        TabSlot::Folder(folder) => folder_row(folder.id),
    });
    shell.server_tabs.end(current.as_ref());
    let track = div()
        .flex()
        .items_end()
        .gap(px(GAP))
        .children(drawn)
        .children(more);
    div()
        .id("server-tabs")
        .on_key_down(cx.listener(|this, ev, window, cx| {
            if this.server_tabs.on_key(ev, window, cx) {
                cx.stop_propagation();
            }
        }))
        .debug_selector(|| "server-tabs".into())
        .relative()
        .w_full()
        .h(t.layout.tab_row_height)
        .pl(px(ROW_LEFT))
        .pr(px(row_right(window)))
        .bg(t.colors.bg_tertiary)
        .child(width_probe(Rc::clone(&shell.tabs_width)))
        .child(
            div()
                .size_full()
                .flex()
                .items_end()
                .gap(px(ADD_GAP))
                .border_t_1()
                .border_color(t.colors.border)
                .child(track)
                .child(div().self_center().child(add)),
        )
}
