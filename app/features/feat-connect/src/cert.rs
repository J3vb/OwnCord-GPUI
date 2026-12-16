//! The certificate prompt (TLS-2 first use, TLS-5 change), with the
//! current client's text and look (J3vb/OwnCord
//! `Client/src/styles/login.css`: `.cert-*`). Its screen design is open
//! (section 10.9 item 8); this is the current client's dialog content in a
//! plain overlay card.

use gpui::{
    App, Context, FontWeight, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};

use crate::backend::CertPrompt;
use crate::view::ConnectView;

/// The prompt's card.
pub struct CertificateCard {
    prompt: CertPrompt,
    screen: WeakEntity<ConnectView>,
}

impl CertificateCard {
    /// A card for `prompt`, answering to `screen`.
    pub fn new(prompt: CertPrompt, screen: WeakEntity<ConnectView>) -> Self {
        Self { prompt, screen }
    }
}

fn row(label: Key, value: SharedString, highlight: bool, cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    div()
        .flex()
        .py(px(4.))
        .child(
            div()
                .w(px(90.))
                .flex_none()
                .text_color(t.colors.text_faint)
                .child(Text::new(label).resolve()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(if highlight {
                    t.colors.yellow
                } else {
                    t.colors.text_normal
                })
                .child(value),
        )
}

impl Render for CertificateCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(cx);
        let change = self.prompt.previous.is_some();
        let (heading, description, accept) = if change {
            (
                Key::CertMismatchHeading,
                Key::CertMismatchDescription,
                Key::CertMismatchAccept,
            )
        } else {
            (
                Key::CertFirstUseHeading,
                Key::CertFirstUseDescription,
                Key::CertFirstUseAccept,
            )
        };
        let (trust, reject) = (self.screen.clone(), self.screen.clone());
        div()
            .w(px(440.))
            .p(t.space.s6)
            .rounded(t.radius.lg)
            .bg(t.colors.bg_primary)
            .border_1()
            .border_color(t.colors.border)
            .child(
                div()
                    .mx_auto()
                    .mb(t.space.s4)
                    .size(px(64.))
                    .rounded_full()
                    .bg(t.colors.yellow.opacity(0.12)),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .mb(t.space.s2)
                    .text_size(t.text.xl)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    .child(Text::new(heading).resolve()),
            )
            .child(
                div()
                    .mb(px(20.))
                    .text_center()
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(description).resolve()),
            )
            .child(
                div()
                    .mb(t.space.s4)
                    .px(t.space.s4)
                    .py(px(14.))
                    .rounded(t.radius.sm)
                    .bg(t.colors.bg_tertiary)
                    .text_size(t.text.xs)
                    .child(row(Key::CertHost, self.prompt.host.clone(), false, cx))
                    .when_some(self.prompt.previous.clone(), |d, prev| {
                        d.child(row(Key::CertPrevious, prev, false, cx))
                    })
                    .child(row(
                        if change {
                            Key::CertCurrent
                        } else {
                            Key::CertFingerprint
                        },
                        self.prompt.fingerprint.clone(),
                        true,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .gap(t.space.s2)
                    .mt(t.space.s2)
                    .child(
                        Button::new("cert-reject", ButtonKind::Ghost, Text::new(Key::CertReject))
                            .on_click(move |window, cx| {
                                reject
                                    .update(cx, |v, cx| v.reject_certificate(window, cx))
                                    .ok();
                            }),
                    )
                    .child(
                        Button::new("cert-accept", ButtonKind::Primary, Text::new(accept))
                            .on_click(move |window, cx| {
                                trust
                                    .update(cx, |v, cx| v.trust_certificate(window, cx))
                                    .ok();
                            }),
                    ),
            )
    }
}
