//! What stands in the card of a call that rings, from the top down.
//!
//! The looks are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/deck-call.css` and `incoming-call.css`.

use gpui::{
    App, FontWeight, Hsla, InteractiveElement as _, ParentElement as _, SharedString, Styled as _,
    div, px,
};
use owncord_client::types::{IncomingCall, SessionId, UserStatus};
use owncord_services::{Spot, avatar_picture};
use owncord_ui::components::key_chip;
use owncord_ui::components::{status_color, status_label};
use owncord_ui::{Avatar, AvatarPicture, Key, Text, Theme, ThemeTokens, UserText};
use owncord_viewmodel::ViewModels;

use crate::views::call_server::CallServer;
use crate::views::dm_data::peer_status;

/// Who calls, as the card says it.
pub(super) struct Caller {
    pub(super) group: bool,
    title: SharedString,
    line: SharedString,
    avatar: SharedString,
    picture: Option<AvatarPicture>,
    pub(super) status: Option<UserStatus>,
}

pub(super) fn caller(m: &ViewModels, session: SessionId, ring: &IncomingCall, cx: &App) -> Caller {
    let entry = m.direct.read(cx).entry(session, ring.channel);
    let peer = entry.and_then(|e| e.row.peers.iter().find(|p| p.id == ring.from));
    let name = peer.map_or(&ring.username, |p| {
        if p.display_name.is_empty() {
            &p.username
        } else {
            &p.display_name
        }
    });
    let name = UserText::new(name.to_string()).0;
    let calls = (Text::new(Key::CallCardCalls).arg("name", name.clone())).resolve();
    let group = entry.filter(|e| e.row.is_group);
    let picture = m
        .avatar_of(session, ring.from, cx)
        .and_then(|a| avatar_picture(session, &a, Spot("caller", ring.from.get())));
    let (title, line) = match group {
        Some(group) => (UserText::new(group.title.to_string()).0, calls),
        None => (calls, Text::new(Key::CallCardIncoming).resolve()),
    };
    Caller {
        group: group.is_some(),
        title,
        line,
        avatar: name,
        picture,
        status: match group {
            Some(_) => peer.map(|p| p.status),
            None => entry.map(|e| peer_status(m, session, e, cx)),
        },
    }
}

/// "Incoming call", over the whole width.
pub(super) fn head(group: bool, t: &ThemeTokens) -> gpui::Div {
    let c = t.colors;
    let words = if group {
        Key::CallCardGroup
    } else {
        Key::CallCardDirect
    };
    div()
        .h(px(33.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(6.))
        .border_b_1()
        .border_color(c.border)
        .bg(c.bg_tertiary)
        .text_size(t.text.xxs)
        .font_weight(FontWeight::BOLD)
        .text_color(c.text_muted)
        .child(dot(c.green))
        .child(Text::new(words).resolve().to_uppercase())
}

fn dot(color: Hsla) -> gpui::Div {
    div().flex_none().size(px(8.)).rounded_full().bg(color)
}

/// Who calls, with the server of the call when there are more.
pub(super) fn who(who: &Caller, server: Option<CallServer>, t: &ThemeTokens) -> gpui::Div {
    let c = t.colors;
    let avatar = Avatar::new(who.avatar.clone(), px(40.))
        .picture(who.picture.clone())
        .ring(c.green);
    let words = div()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .truncate()
                .text_size(t.text.lg)
                .line_height(px(19.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_normal)
                .child(who.title.clone()),
        )
        .child(
            div()
                .truncate()
                .text_size(t.text.xs)
                .line_height(px(16.))
                .text_color(c.text_muted)
                .child(who.line.clone()),
        )
        .children(server);
    div()
        .px(px(12.))
        .pt(px(12.))
        .pb(px(9.))
        .flex()
        .items_center()
        .gap(px(12.))
        .child(avatar)
        .child(words)
}

/// The caller's status and the last message.
pub(super) fn meta(
    status: Option<UserStatus>,
    last: Option<SharedString>,
    t: &ThemeTokens,
) -> gpui::Div {
    let c = t.colors;
    let status = status.map(|status| {
        div()
            .debug_selector(|| "call-card-status".into())
            .flex_none()
            .h(px(22.))
            .px(px(7.))
            .flex()
            .items_center()
            .gap(px(6.))
            .border_1()
            .border_color(c.border_strong)
            .child(dot(status_color(status, &c)))
            .child(Text::new(status_label(status)).resolve())
    });
    div()
        .px(px(12.))
        .pb(px(10.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(t.text.xs)
        .text_color(c.text_normal)
        .children(status)
        .children(last.map(|last| {
            div()
                .debug_selector(|| "call-card-last".into())
                .min_w_0()
                .truncate()
                .text_color(c.text_muted)
                .child(last)
        }))
}

/// The keys that answer (`ring_keys` of the app).
pub(super) fn keys(cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    let word = |key| div().ml(px(5.)).mr(px(12.)).child(Text::new(key).resolve());
    let chip = |key| {
        key_chip(Text::new(key).resolve(), cx)
            .px(px(4.))
            .py_0()
            .border_color(t.colors.border_control)
            .line_height(px(14.))
            .text_color(t.colors.text_muted)
    };
    div()
        .debug_selector(|| "call-card-keys".into())
        .px(px(12.))
        .pb(px(6.))
        .h(px(30.))
        .flex()
        .items_center()
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(chip(Key::CallCardAcceptKey))
        .child(word(Key::CallCardAcceptWord))
        .child(chip(Key::CallCardDeclineKey))
        .child(word(Key::CallCardDeclineWord))
}
