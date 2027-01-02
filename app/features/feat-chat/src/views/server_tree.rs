//! The top of the channel list (UI-150): a strip with the server menu and a
//! button for each right the user has, and under it the server itself, from
//! which the channels hang.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/server-header/serverHeader.ts`; sizes and colours
//! follow `Client/src/styles/app/server-tree.css`.

use gpui::{
    App, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::SessionId;
use owncord_client::{AdminSection, admin_panel_url};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, Text, Theme, streamer};
use owncord_viewmodel::{ConnectionBadge, Right, ViewModels};

use super::chrome::lamp;
use super::server_menu::server_items;
use super::shell::ServerShell;

/// The side of a button in the strip, and of its icon.
const TOOL: (f32, f32) = (24., 14.);

/// The strip with the title and the buttons of `session`.
pub(super) fn strip(shell: &ServerShell, session: SessionId, cx: &Context<ServerShell>) -> Div {
    let t = Theme::of(cx);
    let c = t.colors;
    let (models, me) = (shell.models.clone(), cx.entity().downgrade());
    let menu = Text::new(Key::ServerMenuButton);
    let menu = Button::tool("server-menu", IconName::Menu, menu, TOOL, cx)
        .with_menu_from(move |cx| server_items(&models, &me, session, cx));
    let title = Text::new(Key::ServerTree).resolve().to_uppercase();
    div()
        .debug_selector(|| "server-strip".into())
        .flex_none()
        .min_h(t.layout.row(px(25.)))
        .px(px(6.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .border_b_1()
        .border_color(c.border)
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(title),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(named("server-menu", menu))
                .children(buttons(shell, session, cx)),
        )
}

/// A button of the strip, called `name` in tests.
fn named(name: &'static str, button: impl IntoElement) -> Div {
    div().debug_selector(move || name.into()).child(button)
}

/// The buttons `session`'s user has the right to.
fn buttons(shell: &ServerShell, session: SessionId, cx: &Context<ServerShell>) -> Vec<Div> {
    let rights = shell.models.read(cx).rights(session, cx);
    let tool = |id, glyph, label| Button::tool(id, glyph, Text::new(label), TOOL, cx);
    let mut buttons = Vec::new();
    if rights.has(Right::MANAGE_INVITES) {
        let source = shell.menu_source(session);
        let button = tool("server-invite", IconName::UserPlus, Key::InviteTitle)
            .on_click(move |window, cx| source.open_invites(window, cx));
        buttons.push(named("server-invite", button));
    }
    if rights.has(Right::VIEW_AUDIT_LOG) {
        let models = shell.models.clone();
        let id = "server-audit-log";
        let button = tool(id, IconName::ScrollText, Key::ServerAuditLog).on_click(move |_, cx| {
            open_admin_panel(&models, session, Some(AdminSection::Audit), cx);
        });
        buttons.push(named(id, button));
    }
    if rights.has(Right::MODERATE_MEMBERS) {
        let navigator = shell.models.read(cx).navigator.clone();
        let id = "server-moderation";
        let button = tool(id, IconName::Shield, Key::ServerModeration)
            .lit(navigator.read(cx).moderation_open(), cx)
            .on_click(move |_, cx| {
                navigator.update(cx, |n, cx| {
                    n.toggle_moderation();
                    cx.notify();
                });
            });
        buttons.push(named(id, button));
    }
    buttons
}

/// The server: whether there is a connection, its name, and how many are
/// online once that is known.
pub(super) fn root(
    badge: ConnectionBadge,
    key: &str,
    server: SharedString,
    online: Option<usize>,
    cx: &App,
) -> Div {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .debug_selector(|| "server-root".into())
        .flex_none()
        .min_h(t.layout.row(px(26.)))
        .mb(px(2.))
        .pl(px(12.))
        .pr(px(6.))
        .py(px(2.))
        .flex()
        .items_center()
        .gap(px(6.))
        .child(lamp(badge, cx).debug_selector(|| "server-lamp".into()))
        .child(
            div()
                .debug_selector(|| "server-name".into())
                .min_w_0()
                .truncate()
                .text_size(t.text.md)
                .font_weight(FontWeight::BOLD)
                .text_color(c.header_primary)
                .child(streamer::server_name(key, server, cx)),
        )
        .when_some(online, |d, n| {
            let online = Text::new(Key::ServerOnline).arg("count", n.to_string());
            d.child(
                div()
                    .debug_selector(|| "server-online".into())
                    .flex_none()
                    .ml_auto()
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(online.resolve()),
            )
        })
}

/// Opens the admin panel of `session`'s server in the browser, which signs
/// in there on its own.
pub(super) fn open_admin_panel(
    models: &Entity<ViewModels>,
    session: SessionId,
    section: Option<AdminSection>,
    cx: &mut App,
) {
    let key = models.read(cx).server_key(session, cx).cloned();
    if let Some(url) = key.and_then(|key| admin_panel_url(&key, section)) {
        cx.open_url(&url);
    }
}
