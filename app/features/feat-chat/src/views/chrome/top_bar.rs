//! The first row of the top bar (`docs/design/UI-10.md`): the server's name,
//! the search field in the middle, the connection and the member list's
//! button; the window buttons come from the kit's title bar. The look is
//! J3vb/OwnCord's (AGPL-3.0, `Client/src/features/deck/deckTopBar.ts` and
//! `Client/src/styles/app/deck.css`).

use gpui::{
    App, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::chrome::{TopBar, TopBarControl as _};
use owncord_ui::kit::{IconName, tooltip};
use owncord_ui::{AppIcon, Button, Key, ServerIcon, ServerPictures, Text, Theme, streamer};
use owncord_viewmodel::{ConnectionBadge, MainContent, ServerEntry};

use super::more_tabs::servers_button;
use super::server_tabs::server_tabs;
use crate::actions::ToggleMembers;
use crate::views::shell::{Fold, ServerShell};

/// The space at the left of the bar, and before the window buttons.
const LEFT: f32 = 6.;
pub(super) const RIGHT: f32 = 14.;
/// Up to this width search is an icon and the Servers button has no text.
const SMALL: f32 = 640.;
/// The space between the buttons of a phone's bar.
const PHONE_GAP: f32 = 8.;

fn badge_text(badge: ConnectionBadge) -> Key {
    match badge {
        ConnectionBadge::Connected => Key::Connected,
        ConnectionBadge::Connecting | ConnectionBadge::NeedsCertificate => Key::Connecting,
        ConnectionBadge::Reconnecting => Key::Reconnecting,
        ConnectionBadge::Ended => Key::SignedOut,
        ConnectionBadge::Offline => Key::Offline,
    }
}

/// Whether a window has so little room that the bar's buttons lose their
/// texts.
pub(in crate::views) fn small(window: &Window) -> bool {
    window.viewport_size().width <= px(SMALL)
}

/// The button that opens the channel list where the window has no room for
/// it (UI-10).
pub(in crate::views) fn sidebar_menu(cx: &Context<ServerShell>) -> impl IntoElement + use<> {
    let me = cx.entity().downgrade();
    let label = Text::new(Key::ChannelsMenu);
    let button = Button::tool("sidebar-menu", IconName::Menu, label, (28., 18.), cx);
    div()
        .debug_selector(|| "sidebar-menu".into())
        .flex_none()
        .top_bar_control()
        .child(button.on_click(move |_, cx| {
            me.update(cx, |s, cx| s.toggle_sidebar(cx)).ok();
        }))
}

/// The name of `server`, as streamer mode has it.
fn shown_name(server: &ServerEntry, cx: &App) -> SharedString {
    streamer::server_text(&server.key, &server.name, cx)
}

/// The icon and the name of the server on screen; the app's own icon while
/// the server has none.
fn server_name(active: Option<&ServerEntry>, cx: &App) -> Div {
    let t = *Theme::of(cx);
    let row = div().min_w_0().flex().items_center().gap(px(8.));
    let picture = active.filter(|e| ServerPictures::shows(&e.key, cx));
    let row = match picture {
        Some(e) => {
            let (key, name) = (e.key.to_string(), e.name.to_string());
            row.child(ServerIcon::new(key, name, px(18.)))
        }
        None => row.child(AppIcon::new(px(18.))),
    };
    row.children(active.map(|e| {
        div()
            .debug_selector(|| "top-server-name".into())
            .min_w_0()
            .truncate()
            .text_size(t.text.lg)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.header_primary)
            .child(shown_name(e, cx))
    }))
}

/// The lamp of a connection: green, yellow while it is being made, or red.
pub(in crate::views) fn lamp(badge: ConnectionBadge, cx: &App) -> Div {
    let c = Theme::of(cx).colors;
    let color = c.sign(match badge {
        ConnectionBadge::Connected => c.green,
        ConnectionBadge::Offline | ConnectionBadge::Ended => c.red,
        _ => c.yellow,
    });
    div().flex_none().size(px(8.)).rounded_full().bg(color)
}

/// The connection's lamp and, unless it is `small`, its word.
fn connection(badge: ConnectionBadge, small: bool, cx: &App) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    div()
        .id("connection-state")
        .debug_selector(|| "connection-state".into())
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(t.text.xs)
        .text_color(c.text_muted)
        .child(lamp(badge, cx))
        .map(|d| {
            let word = Text::new(badge_text(badge)).resolve();
            if small {
                d.tooltip(tooltip(word))
            } else {
                d.child(div().min_w_0().truncate().child(word))
            }
        })
}

/// The button of the member list, or of the profile beside a 1:1 direct
/// message; it is lit while that shows.
fn members_button(shell: &ServerShell, fold: Fold, cx: &Context<ServerShell>) -> Div {
    let label = if shell.dm_partner(cx).is_some() {
        Key::PersonPanelToggle
    } else {
        Key::MemberListToggle
    };
    let on = shell.right_column_shown(fold, cx);
    let me = cx.entity().downgrade();
    let glyph = IconName::Users;
    div()
        .debug_selector(|| "toggle-members".into())
        .flex_none()
        .top_bar_control()
        .child(
            Button::tool("toggle-members", glyph, Text::new(label), (26., 18.), cx)
                .outlined(false, cx)
                .pressed(on, cx)
                .on_click(move |window, cx| {
                    me.update(cx, |s, cx| s.toggle_members(&ToggleMembers, window, cx))
                        .ok();
                }),
        )
}

/// The top bar, with the server tabs in a row of their own unless the
/// window is too small for one.
pub(in crate::views) fn top_bar(
    shell: &ServerShell,
    window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let active = shell.models.read(cx).servers.read(cx).active().cloned();
    let ended = active.as_ref().is_some_and(|e| e.ended.is_some());
    let badge = (active.as_ref()).map_or(ConnectionBadge::Offline, |e| e.badge);
    let fold = ServerShell::fold(window, cx);
    let folded = t.layout.folds_tabs(window.viewport_size());
    let phone = ServerShell::on_phone(window, cx);
    let tabs = (!folded).then(|| server_tabs(shell, window, cx).into_any_element());
    let words = if phone {
        active.as_ref().map(|e| shown_name(e, cx))
    } else {
        (!small(window)).then(|| Text::new(Key::ServersHeading).resolve())
    };
    let servers = folded.then(|| servers_button(shell, words, window, cx));
    // Every other page has it in its own header.
    let page = shell.content(cx) == Some(MainContent::Moderation);
    let menu = (fold == Fold::Narrow && page).then(|| sidebar_menu(cx).into_any_element());
    let search = super::super::search_window::search_button(shell, window, cx);
    // Both sides are as wide as each other, so search stands in the middle.
    let side = || div().flex_1().w_0().min_w_0().flex().items_center();
    let gap = px(if phone { PHONE_GAP } else { 6. });
    let start = side()
        .gap(gap)
        .children(servers)
        .children(menu)
        // A phone has it in the Servers button.
        .when(!phone, |d| {
            d.child(server_name(active.as_ref(), cx).pl(px(6.)))
        });
    let end = side()
        .when(phone, |d| d.flex_none().w_auto())
        .justify_end()
        .gap(gap)
        .children(owncord_ui::chrome::in_top_bar(cx))
        // Only while the chat is connected, as the current client.
        .when(badge == ConnectionBadge::Connected && !folded, |d| {
            d.child(shell.ping.clone())
        })
        .child(connection(badge, phone, cx))
        .when(!ended, |d| d.child(members_button(shell, fold, cx)))
        .children(phone.then(|| shell.dock().update(cx, |d, cx| d.in_top_bar(cx))));
    let bar = TopBar::new()
        .h(t.layout.top_bar_height)
        // Instead of the kit's own.
        .pl(px(0.))
        .bg(c.bg_tertiary)
        .border_color(c.bg_tertiary)
        .child(
            div()
                .flex_1()
                // The kit's bar takes its least width from what this holds.
                .w_0()
                .min_w_0()
                .h_full()
                .pl(px(LEFT))
                .pr(px(if phone { LEFT } else { RIGHT }))
                .flex()
                .items_center()
                .gap(gap)
                .child(start)
                .child(search)
                .child(end),
        )
        .second_row(tabs);
    div()
        .flex_none()
        .debug_selector(|| "top-bar".into())
        .child(bar)
}
