//! How the steps of Add a phone are drawn (UI-171).

use std::time::Instant;

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div, px,
};
use owncord_client::device_codes::add_phone::PhoneSeen;
use owncord_ui::qr::{self, QrCode};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText, device_text, streamer};
use owncord_viewmodel::{DeviceLabel, device_label};

use super::{AddPhoneForm, Step};

/// Widest the password field gets, as the page's other forms.
const FIELD_WIDTH: f32 = 360.;
/// The width of the number field.
const NUMBER_WIDTH: f32 = 96.;
/// The width of the code.
const CODE: f32 = 220.;

fn text(key: Key) -> SharedString {
    Text::new(key).resolve()
}

fn note(content: impl IntoElement, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        .child(content)
}

fn heading(key: Key, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .text_size(t.text.md)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.header_primary)
        .child(text(key))
        .into_any_element()
}

/// In place of a code that must not be seen now.
fn covered(cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    // As wide as the box, or it would stay one line.
    let line = div().w_full().child(text(Key::AddPhoneCovered));
    note(line, cx)
        .debug_selector(|| "add-phone-covered".into())
        .flex_none()
        .size(px(CODE))
        .p(t.space.s4)
        .rounded(t.radius.md)
        .bg(t.colors.bg_tertiary)
        .flex()
        .items_center()
        .text_center()
}

fn device_line(seen: &PhoneSeen, cx: &App) -> AnyElement {
    let device = match device_label(&seen.device) {
        // Only the app on a phone scans codes.
        DeviceLabel::Desktop => text(Key::AddPhoneApp),
        label => device_text(label),
    };
    let ip = UserText::new(seen.ip.clone()).0;
    let line = Text::new(Key::AddPhoneDevice)
        .arg("device", device)
        .arg("ip", ip.clone());
    streamer::cover_in(line.resolve(), &ip, cx)
}

type Cx<'a> = Context<'a, AddPhoneForm>;

impl AddPhoneForm {
    fn send_button(&self, key: Key, cx: &Cx) -> AnyElement {
        let me = cx.entity().downgrade();
        let button = Button::new("add-phone-send", ButtonKind::Primary, Text::new(key))
            .loading(self.busy)
            .disabled(self.busy)
            .on_click(move |window, cx| {
                me.update(cx, |this, cx| this.submit(window, cx)).ok();
            });
        div()
            .debug_selector(|| "add-phone-send".into())
            .child(button)
            .into_any_element()
    }

    fn password_step(&self, cx: &Cx) -> Vec<AnyElement> {
        let t = Theme::of(cx);
        if let Some(host) = &self.only_here {
            let line = Text::new(Key::AddPhoneOnlyHere).arg("host", host.clone());
            return vec![
                note(line.resolve(), cx)
                    .debug_selector(|| "add-phone-only-here".into())
                    .into_any_element(),
            ];
        }
        let field = div()
            .w_full()
            .max_w(px(FIELD_WIDTH))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(t.text.sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text(Key::AddPhonePasswordLabel)),
            )
            .child(
                div()
                    .debug_selector(|| "add-phone-password".into())
                    .child(self.password.render_password("add-phone-password".into())),
            );
        vec![
            note(text(Key::AddPhonePassword), cx).into_any_element(),
            field.into_any_element(),
            self.send_button(Key::AddPhoneShow, cx),
        ]
    }

    fn code_step(&self, code: &QrCode, until: Instant, window: &Window, cx: &Cx) -> AnyElement {
        let left = until.saturating_duration_since(cx.background_executor().now());
        let left = Text::new(Key::AddPhoneLeft).arg("left", qr::time_left(left));
        // Somebody may be looking along, or the screen is shared.
        let card = if streamer::on(cx) || !window.is_window_active() {
            covered(cx).into_any_element()
        } else {
            qr::card(Some(code), px(CODE), cx).into_any_element()
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(Theme::of(cx).space.s6)
            .child(card)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(heading(Key::AddPhoneScan, cx))
                    .child(note(qr::steps(Key::AddPhoneSteps, cx), cx))
                    .child(note(left.resolve(), cx)),
            )
            .into_any_element()
    }

    fn number_step(&self, seen: &PhoneSeen, cx: &Cx) -> Vec<AnyElement> {
        let me = cx.entity().downgrade();
        let refuse = Button::new(
            "add-phone-refuse",
            ButtonKind::Secondary,
            Text::new(Key::AddPhoneRefuse),
        )
        .disabled(self.busy)
        .on_click(move |window, cx| {
            me.update(cx, |this, cx| this.turn_down(window, cx)).ok();
        });
        let row = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .debug_selector(|| "add-phone-number".into())
                    .w(px(NUMBER_WIDTH))
                    .child(self.number.render("add-phone-number".into())),
            )
            .child(self.send_button(Key::AddPhoneApprove, cx))
            .child(
                div()
                    .debug_selector(|| "add-phone-refuse".into())
                    .child(refuse),
            );
        vec![
            heading(Key::AddPhoneNumber, cx),
            note(device_line(seen, cx), cx).into_any_element(),
            note(text(Key::AddPhoneNotYours), cx).into_any_element(),
            row.into_any_element(),
        ]
    }
}

impl Render for AddPhoneForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut parts = match &self.step {
            Step::Password => self.password_step(cx),
            Step::Code { qr, until } => vec![self.code_step(qr, *until, window, cx)],
            Step::Number(seen) => self.number_step(seen, cx),
            Step::Finishing => vec![
                note(text(Key::AddPhoneFinishing), cx)
                    .debug_selector(|| "add-phone-finishing".into())
                    .into_any_element(),
            ],
        };
        if let Some(why) = self.problem {
            let t = Theme::of(cx);
            let line = div()
                .debug_selector(|| "add-phone-problem".into())
                .text_size(t.text.sm)
                .text_color(t.colors.text_danger)
                .child(text(why));
            // Over the buttons.
            let at = parts.len().saturating_sub(1);
            parts.insert(at, line.into_any_element());
        }
        div()
            .debug_selector(|| "add-phone".into())
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(10.))
            .children(parts)
    }
}
