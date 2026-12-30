//! How the code and the number are drawn (UI-170).

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div, px,
};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText, qr, streamer};

use super::{QrSignIn, Shows};
use crate::view::ConnectView;

/// The width of the code.
const CODE: f32 = 236.;
/// The size of the number.
const NUMBER: f32 = 48.;

fn heading(key: Key, cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    div()
        .text_size(t.text.lg)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.header_primary)
        .child(Text::new(key).resolve())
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
            heading(Key::QrSignInTitle, cx).into_any_element(),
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
        let mut back = Key::QrSignInUsePassword;
        let mut parts = Vec::new();
        if let Shows::Number(shown) = &self.shows {
            back = Key::Cancel;
            let hint = Text::new(Key::QrSignInNumberHint)
                .arg("username", UserText::new(shown.username.clone()).0);
            parts.extend([
                heading(Key::QrSignInNumber, cx).into_any_element(),
                div()
                    .debug_selector(|| "qr-sign-in-number".into())
                    .text_size(px(NUMBER))
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    .child(SharedString::from(shown.number.clone()))
                    .into_any_element(),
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
            .child(
                div()
                    .debug_selector(|| "qr-sign-in-back-place".into())
                    .w_full()
                    .mt(t.space.s2)
                    .child(
                        Button::new("qr-sign-in-back", ButtonKind::Secondary, Text::new(back))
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
    /// The way in by phone, under Sign in.
    pub(crate) fn qr_button(&self, busy: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let me = cx.entity().downgrade();
        let button = Button::new(
            "qr-sign-in",
            ButtonKind::Secondary,
            Text::new(Key::QrSignIn),
        );
        let row = div().debug_selector(|| "qr-sign-in-button".into());
        row.mt(Theme::of(cx).space.s3).child(
            button
                .leading_icon(IconName::QrCode)
                .large()
                .full_width()
                .disabled(busy || self.sign_in_blocked())
                .on_click(move |window, cx| {
                    me.update(cx, |v, cx| v.open_qr_sign_in(window, cx)).ok();
                }),
        )
    }
}
