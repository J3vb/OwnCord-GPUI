//! The top bar and the bottom bar of option D (section 10.1).
//!
//! Server tabs, the search field, DM tabs and the Direct button are
//! placeholders with the simplest neutral look until their design is
//! picked (section 10.9 items 3 and 5).

use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::chrome::TopBar;
use owncord_ui::components::Avatar;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, Key, Text, Theme};
use owncord_viewmodel::ConnectionBadge;

use super::shell::ServerShell;
use crate::actions::ToggleMembers;

fn badge_text(badge: ConnectionBadge) -> Key {
    match badge {
        ConnectionBadge::Connected => Key::Connected,
        ConnectionBadge::Connecting | ConnectionBadge::NeedsCertificate => Key::Connecting,
        ConnectionBadge::Reconnecting => Key::Reconnecting,
        _ => Key::Offline,
    }
}

/// The merged top bar: server mark and name, server tabs, search, state,
/// member toggle; the window buttons come from the kit's title bar.
pub fn top_bar(shell: &ServerShell, cx: &mut Context<ServerShell>) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let servers = shell.models.read(cx).servers.read(cx).clone();
    let active = servers.active().cloned();
    let name: SharedString = active
        .as_ref()
        .map(|e| SharedString::from(e.name.to_string()))
        .unwrap_or_default();
    let badge = active
        .as_ref()
        .map_or(ConnectionBadge::Offline, |e| e.badge);
    let dot = match badge {
        ConnectionBadge::Connected => c.green,
        ConnectionBadge::Offline | ConnectionBadge::Ended => c.text_faint,
        _ => c.yellow,
    };
    let tabs = servers.entries().iter().enumerate().map(|(i, e)| {
        let is_active = active.as_ref().is_some_and(|a| a.key == e.key);
        div()
            .id(("server-tab", i))
            .h(px(28.))
            .px(t.space.s3)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.sm)
            .text_size(t.text.md)
            .when(is_active, |d| {
                d.bg(c.bg_active).text_color(c.header_primary)
            })
            .when(!is_active, |d| d.text_color(c.text_muted))
            .child(Avatar::new(SharedString::from(e.name.to_string()), px(16.)))
            .child(
                div()
                    .truncate()
                    .max_w(px(160.))
                    .child(SharedString::from(e.name.to_string())),
            )
    });
    let me = cx.entity().downgrade();
    let bar = TopBar::new()
        .h(t.layout.top_bar_height)
        .bg(c.bg_tertiary)
        .border_color(c.bg_tertiary)
        .child(
            div()
                .flex()
                .items_center()
                .gap(t.space.s4)
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(t.space.s2)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.header_primary)
                        .child(Avatar::new(name.clone(), px(22.)))
                        .child(div().truncate().max_w(px(180.)).child(name)),
                )
                .child(div().flex().gap(t.space.s1).children(tabs)),
        )
        .child(
            div()
                .id("search")
                .debug_selector(|| "search".into())
                .w(px(360.))
                .flex_shrink(1.)
                .min_w(px(120.))
                .h(px(28.))
                .px(t.space.s3)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .rounded(t.radius.sm)
                .bg(c.bg_input)
                .border_1()
                .border_color(c.border_control)
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(icon(IconName::Search).size(px(14.)))
                .child(
                    div()
                        .truncate()
                        .child(Text::new(Key::SearchPlaceholder).resolve()),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(t.space.s3)
                .pr(t.space.s2)
                .child(
                    div()
                        .id("connection-state")
                        .flex()
                        .items_center()
                        .gap(t.space.s2)
                        .text_size(t.text.sm)
                        .text_color(c.text_muted)
                        .child(div().size(px(8.)).rounded_full().bg(dot))
                        .child(Text::new(badge_text(badge)).resolve()),
                )
                .child(
                    Button::icon(
                        "toggle-members",
                        IconName::Users,
                        Text::new(Key::MemberListToggle),
                    )
                    .on_click(move |window, cx| {
                        me.update(cx, |s, cx| s.toggle_members(&ToggleMembers, window, cx))
                            .ok();
                    }),
                ),
        );
    div()
        .flex_none()
        .debug_selector(|| "top-bar".into())
        .child(bar)
}

/// The bottom bar: the user bar under the sidebar, then DM tabs and the
/// Direct button at the far right.
pub fn bottom_bar(shell: &ServerShell, cx: &mut Context<ServerShell>) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let servers = shell.models.read(cx).servers.read(cx).clone();
    let user: SharedString = servers
        .active()
        .and_then(|e| e.user_name.as_ref())
        .map(|n| SharedString::from(n.to_string()))
        .unwrap_or_default();
    let me = cx.entity().downgrade();
    let card = |d: gpui::Div| {
        d.h_full()
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
    };
    div()
        .h(t.layout.bottom_bar_height)
        .flex_none()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .p(t.space.s2)
        .child(
            card(div())
                .debug_selector(|| "user-bar".into())
                .w(t.layout.sidebar_width)
                .flex_none()
                .px(t.space.s2)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .child(Avatar::new(user.clone(), px(32.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(t.text.md)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.header_primary)
                                .child(user),
                        )
                        .child(
                            div()
                                .text_size(t.text.xs)
                                .text_color(c.text_muted)
                                .child(Text::new(Key::Online).resolve()),
                        ),
                )
                // Mic, deafen and settings arrive with the voice and
                // settings lanes; they show without effect until then.
                .child(Button::icon(
                    "user-mute",
                    IconName::Mic,
                    Text::new(Key::Mute),
                ))
                .child(Button::icon(
                    "user-deafen",
                    IconName::Headphones,
                    Text::new(Key::Deafen),
                ))
                .child(Button::icon(
                    "user-settings",
                    IconName::Settings,
                    Text::new(Key::Settings),
                )),
        )
        .child(div().flex_1())
        .child(
            card(div())
                .id("direct")
                .debug_selector(|| "direct".into())
                .flex_none()
                .px(t.space.s4)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .cursor_pointer()
                .text_size(t.text.md)
                .text_color(c.text_normal)
                .hover(move |s| s.bg(c.bg_hover))
                .on_click(move |_, _, cx| {
                    me.update(cx, |s, cx| s.toggle_direct(cx)).ok();
                })
                .child(icon(IconName::MessageSquare).size(px(16.)))
                .child(Text::new(Key::Direct).resolve()),
        )
}
