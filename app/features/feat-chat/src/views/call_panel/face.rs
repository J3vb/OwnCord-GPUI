//! The pictures of who is in a DM's call: their ring, their marks, and all of
//! them on the stage.
//!
//! The looks are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/dm-call.css`.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, BoxShadow, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, WeakEntity, div, point, px,
};
use owncord_client::types::SessionId;
use owncord_services::{Spot, avatar_picture};
use owncord_ui::kit::{IconName, calling, icon, tooltip};
use owncord_ui::{Avatar, Key, Text, Theme, play_on_hover};

use super::{CallPanel, Person, Presence, Shown};
use crate::views::identity::{not_decrypted_mark, shield_mark};
use crate::views::shell::ServerShell;

/// How large a picture is on the stage, and in the row.
const LARGE: f32 = 80.;
pub(super) const SMALL: f32 = 32.;
/// The widest name below one.
const NAME_W: f32 = 140.;

/// The ring of somebody who speaks: a green line with a gap inside it.
fn speaks(green: Hsla, surface: Hsla) -> Vec<BoxShadow> {
    [(green, 6.), (surface, 3.)]
        .map(|(color, spread)| BoxShadow {
            color,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(spread),
            inset: false,
        })
        .into()
}

/// A picture with its ring and its mute or deafen mark. Their shield is at the
/// top right.
pub(super) fn face(
    p: &Person,
    size: f32,
    (shell, session): (&WeakEntity<ServerShell>, SessionId),
    cx: &App,
) -> AnyElement {
    let c = Theme::of(cx).colors;
    let surface = c.bg_tertiary;
    let mark = if p.deafened {
        Some(IconName::HeadphoneOff)
    } else {
        p.muted.then_some(IconName::MicOff)
    };
    let picture = p
        .picture
        .as_deref()
        .and_then(|a| avatar_picture(session, a, Spot("call-face", p.id.get())));
    let avatar = Avatar::new(p.avatar.clone(), px(size)).picture(picture.clone());
    let id = p.id.get();
    let avatar = if p.presence == Presence::Ringing {
        calling(("call-rings", id.unsigned_abs()), avatar, cx)
    } else {
        div()
            .rounded_full()
            .when(p.speaking, |d| {
                d.debug_selector(move || format!("call-speaks-{id}"))
                    .shadow(speaks(c.text_positive, surface))
            })
            .child(avatar)
            .into_any_element()
    };
    let (badge, side, out) = if size < LARGE {
        (18., 12., px(-5.))
    } else {
        (24., 14., px(-4.))
    };
    let round = || {
        div()
            .absolute()
            .size(px(badge))
            .rounded_full()
            .bg(surface)
            .flex()
            .items_center()
            .justify_center()
    };
    play_on_hover(div().id(("call-face", id.unsigned_abs())), &picture)
        .debug_selector(move || format!("call-face-{id}"))
        .relative()
        .flex_none()
        .when(p.presence == Presence::Absent, |d| {
            d.opacity(0.4)
                .tooltip(tooltip(Text::new(Key::CallNotIn).resolve()))
        })
        .child(avatar)
        .children(mark.map(|glyph| {
            round()
                .right(out)
                .bottom(out)
                .text_color(c.text_danger)
                .child(icon(glyph).size(px(side)))
        }))
        .children(p.shield.as_ref().map(|s| {
            round()
                .right(out)
                .top(out)
                .child(shield_mark(shell, session, p.id, s, side, cx))
        }))
        .when(p.shield.as_ref().is_some_and(|s| s.not_decrypted), |d| {
            d.child(
                round()
                    .left(out)
                    .bottom(out)
                    .child(not_decrypted_mark(p.id, side, cx)),
            )
        })
        .into_any_element()
}

impl CallPanel {
    /// Everybody with their picture and name; those who do not fit are a
    /// scroll away.
    pub(super) fn stage(
        s: &Shown,
        shell: &WeakEntity<ServerShell>,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let people = div()
            .w_full()
            // Centred while they fit; more of them scroll from the first.
            .min_h_full()
            .flex()
            .flex_wrap()
            .items_center()
            .content_center()
            .justify_center()
            .gap(t.space.s6)
            .px(t.space.s4)
            .py(t.space.s2)
            .children(s.people.iter().map(|p| {
                let absent = p.presence == Presence::Absent;
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(t.space.s2)
                    .child(face(p, LARGE, (shell, s.session), cx))
                    .child(
                        div()
                            .max_w(px(NAME_W))
                            .truncate()
                            .text_size(t.text.sm)
                            .text_color(if absent { c.text_muted } else { c.text_normal })
                            .child(p.label()),
                    )
            }));
        div()
            .id("call-stage")
            .debug_selector(|| "call-stage".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(people)
    }
}
