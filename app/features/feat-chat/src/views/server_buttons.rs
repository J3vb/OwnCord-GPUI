//! The buttons under the server's name (UI-150), each for a right the user
//! has: without any there is no row. Ported from J3vb/OwnCord
//! `Client/src/features/server-header/serverHeader.ts` (AGPL-3.0).

use gpui::{
    App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    div,
};
use owncord_client::types::SessionId;
use owncord_client::{AdminSection, admin_panel_url};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, Text, Theme};
use owncord_viewmodel::{Right, ViewModels};

use super::shell::ServerShell;

/// The row, or `None` for a user with no right to any of its buttons.
pub(super) fn row(
    shell: &ServerShell,
    session: SessionId,
    cx: &Context<ServerShell>,
) -> Option<impl IntoElement + use<>> {
    let t = Theme::of(cx);
    let rights = shell.models.read(cx).rights(session, cx);
    let mut buttons = Vec::new();
    if rights.has(Right::MANAGE_INVITES) {
        let source = shell.menu_source(session);
        let label = Text::new(Key::InviteTitle);
        buttons.push(
            Button::icon("server-invite", IconName::UserPlus, label)
                .on_click(move |window, cx| source.open_invites(window, cx)),
        );
    }
    if rights.has(Right::VIEW_AUDIT_LOG) {
        let models = shell.models.clone();
        buttons.push(
            Button::icon(
                "server-audit-log",
                IconName::ScrollText,
                Text::new(Key::ServerAuditLog),
            )
            .on_click(move |_, cx| {
                open_admin_panel(&models, session, Some(AdminSection::Audit), cx);
            }),
        );
    }
    if rights.has(Right::MODERATE_MEMBERS) {
        let navigator = shell.models.read(cx).navigator.clone();
        buttons.push(
            Button::icon(
                "server-moderation",
                IconName::Shield,
                Text::new(Key::ServerModeration),
            )
            .selected(navigator.read(cx).moderation_open())
            .on_click(move |_, cx| {
                navigator.update(cx, |n, cx| {
                    n.toggle_moderation();
                    cx.notify();
                });
            }),
        );
    }
    if buttons.is_empty() {
        return None;
    }
    Some(
        div()
            .debug_selector(|| "server-buttons".into())
            .flex()
            .gap(t.space.s1)
            .px(t.space.s2)
            .pb(t.space.s2)
            .children(
                buttons
                    .into_iter()
                    .map(|b| div().flex_1().min_w_0().child(b.small().full_width())),
            ),
    )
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
