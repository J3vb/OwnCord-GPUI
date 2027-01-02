//! How the kinds of menu entries are drawn.

use gpui::{
    App, InteractiveElement as _, ParentElement as _, Pixels, SharedString, Styled as _, Window,
    div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};

use super::{IconName, MenuItem, MenuKey, ServerRow, icon, mention_pill};
use crate::components::key_chip;
use crate::server_marks::{Ground, ServerFace};
use crate::theme::{FINGER, Theme};

/// The room a menu keeps to the top and the bottom of the window.
const MENU_EDGE: Pixels = px(8.);

/// A menu higher than the window scrolls; one that fits stays as it is. A
/// finger gets higher rows.
pub(super) fn sized(menu: PopupMenu, window: &Window, cx: &App) -> PopupMenu {
    menu.max_h(crate::room(window).height - MENU_EDGE * 2.)
        .when(Theme::of(cx).layout.touch, |m| m.row_height(FINGER))
        .scrollable(true)
}

/// An entry with its key at the end; the kit draws only keys that are
/// bound everywhere, and these work in the open menu alone.
pub(super) fn keyed_entry(item: &MenuItem, key: MenuKey) -> PopupMenuItem {
    let (label, red) = (item.label.clone(), item.is_red());
    PopupMenuItem::element(move |_, cx| {
        let t = Theme::of(cx);
        let c = t.colors;
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_between()
            .gap(t.space.s4)
            .child(entry_label(&label, red, cx))
            .child(
                key_chip(key.label(), cx)
                    .debug_selector(move || format!("menu-key-{}", key.label()))
                    .min_w(px(18.))
                    .px(px(4.))
                    .py_0()
                    .flex()
                    .justify_center()
                    .border_color(c.border_control)
                    .text_size(t.text.xxs)
                    .line_height(px(16.))
                    .text_color(c.text_muted),
            )
    })
    .accessibility_label(item.label.clone())
}

/// The label of an entry. The kit writes a red entry in the colour it fills a
/// red button with, which is too dark for words, so red ones are drawn here.
pub(super) fn entry_label(label: &SharedString, red: bool, cx: &App) -> gpui::Div {
    div()
        .when(red, |d| d.text_color(Theme::of(cx).colors.text_danger))
        .child(label.clone())
}

/// A red entry without a key.
pub(super) fn red_entry(label: SharedString) -> PopupMenuItem {
    let name = label.clone();
    PopupMenuItem::element(move |_, cx| entry_label(&label, true, cx)).accessibility_label(name)
}

/// An entry with the mark of one that leaves the app at its end.
pub(super) fn browser_entry(label: SharedString) -> PopupMenuItem {
    let name = label.clone();
    PopupMenuItem::element(move |_, cx| {
        let t = Theme::of(cx);
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_between()
            .gap(t.space.s4)
            .child(label.clone())
            .child(
                icon(IconName::ExternalLink)
                    .size(px(14.))
                    .text_color(t.colors.text_muted),
            )
    })
    .accessibility_label(name)
}

/// The entry of a server.
pub(super) fn server_entry(name: SharedString, server: ServerRow) -> PopupMenuItem {
    let spoken = name.clone();
    PopupMenuItem::element(move |_, cx| {
        let t = Theme::of(cx);
        let face = ServerFace {
            key: server.key.clone(),
            name: name.clone(),
            size: 20.,
            unread: server.unread && server.mentions == 0,
            away: server.away,
        };
        div()
            .flex_1()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .child(face.draw(&Ground::new(t.colors.bg_secondary), cx))
            .child(
                div()
                    .flex_1()
                    .max_w(px(260.))
                    .truncate()
                    .when(server.away.is_some(), |d| d.text_color(t.colors.text_muted))
                    .child(name.clone()),
            )
            .when(server.mentions > 0, |d| {
                d.child(mention_pill(server.mentions, cx))
            })
    })
    .accessibility_label(spoken)
}

/// The room the kit keeps for icons, which a heading does not use.
pub(super) const ICON_ROOM: f32 = 16.;

pub(super) fn detailed_row(
    label: &SharedString,
    detail: SharedString,
    red: bool,
    cx: &App,
) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .flex()
        .flex_col()
        .child(entry_label(label, red, cx))
        .child(
            div()
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(detail),
        )
}
