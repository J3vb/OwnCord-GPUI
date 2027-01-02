//! How the code and the number are drawn (UI-170).

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div, px,
};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText, qr, streamer};

use super::{QrSignIn, Shows};
use crate::backend::PhoneNumber;
use crate::view::ConnectView;

/// The width of the code.
const CODE: f32 = 236.;
/// The size of the number.
const NUMBER: f32 = 48.;

pub(super) fn heading(words: Text, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .text_size(t.text.lg)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.header_primary)
        .child(words.resolve())
        .into_any_element()
}

pub(super) fn big_number(shown: &PhoneNumber, cx: &App) -> AnyElement {
    div()
        .debug_selector(|| "qr-sign-in-number".into())
        .text_size(px(NUMBER))
        .font_weight(FontWeight::BOLD)
        .text_color(Theme::of(cx).colors.header_primary)
        .child(SharedString::from(shown.number.clone()))
        .into_any_element()
}

impl QrSignIn {
    /// Under the code: its server and the time it has left.
    fn under_code(&self, cx: &App) -> AnyElement {
        let Shows::Code { host, until, .. } = &self.shows else {
            return Text::new(Key::QrSignInLoading).resolve().into_any_element();
        };
        let left = until.saturating_duration_since(cx.background_executor().now());
        let text = Text::new(Key::QrSignInRenews)
            .arg("server", host.clone())
            .arg("left", qr::time_left(left));
        streamer::cover_in(text.resolve(), host, cx)
    }

    fn code(&self, cx: &App) -> [AnyElement; 4] {
        let card = match &self.shows {
            // Who scans it knows the server, and may approve this PC as theirs.
            Shows::Code { .. } if streamer::on(cx) => {
                qr::covered(Key::QrSignInCovered, px(CODE), cx).into_any_element()
            }
            Shows::Code { qr, .. } => qr::card(Some(qr), px(CODE), cx).into_any_element(),
            _ => qr::card(None, px(CODE), cx).into_any_element(),
        };
        [
            heading(Text::new(Key::QrSignInTitle), cx),
            qr::steps(Key::QrSignInSteps, cx).into_any_element(),
            card,
            self.under_code(cx),
        ]
    }
}

impl Render for QrSignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let screen = self.screen.clone();
        let mut parts = Vec::new();
        if self.scanned {
            parts.extend(self.scanned_parts(cx));
        } else if let Shows::Number(shown) = &self.shows {
            let hint = Text::new(Key::QrSignInNumberHint)
                .arg("username", UserText::new(shown.username.clone()).0);
            parts.extend([
                heading(Text::new(Key::QrSignInNumber), cx),
                big_number(shown, cx),
                hint.resolve().into_any_element(),
            ]);
        } else {
            parts.extend(self.code(cx));
        }
        div()
            .debug_selector(|| "qr-sign-in".into())
            .track_focus(&self.focus)
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(t.space.s3)
            .text_size(t.text.sm)
            .text_color(t.colors.text_muted)
            .text_center()
            .children(parts)
            .children(self.scanned_button().map(|button| {
                div()
                    .debug_selector(|| "qr-sign-in-next-place".into())
                    .w_full()
                    .mt(t.space.s2)
                    .child(button)
            }))
            .child(
                div()
                    .debug_selector(|| "qr-sign-in-back-place".into())
                    .w_full()
                    .mt(t.space.s2)
                    .child(
                        Button::new(
                            "qr-sign-in-back",
                            ButtonKind::Secondary,
                            Text::new(self.back()),
                        )
                        .large()
                        .full_width()
                        .on_click(move |window, cx| {
                            screen.update(cx, |v, cx| v.cancel_sign_in(window, cx)).ok();
                        }),
                    ),
            )
    }
}

impl ConnectView {
    /// The way in by phone, under Sign in: a device that scans codes shows
    /// none, as in the current client.
    pub(crate) fn qr_button(&self, busy: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let me = cx.entity().downgrade();
        let scans = self.backend().scanner().is_some();
        let words = if scans {
            Key::QrScanButton
        } else {
            Key::QrSignIn
        };
        let button = Button::new("qr-sign-in", ButtonKind::Secondary, Text::new(words));
        let row = div().debug_selector(|| "qr-sign-in-button".into());
        row.mt(Theme::of(cx).space.s3).child(
            button
                .leading_icon(IconName::QrCode)
                .large()
                .full_width()
                .disabled(busy || self.sign_in_blocked())
                .on_click(move |window, cx| {
                    me.update(cx, |v, cx| {
                        if scans {
                            v.open_scan(window, cx);
                        } else {
                            v.open_qr_sign_in(window, cx);
                        }
                    })
                    .ok();
                }),
        )
    }
}
