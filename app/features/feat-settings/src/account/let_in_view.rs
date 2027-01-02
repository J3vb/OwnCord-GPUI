//! How the steps of letting a computer in are drawn (UI-171).

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, px,
};
use owncord_client::device_codes::add_phone::PhoneSeen;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText, device_text, streamer};
use owncord_viewmodel::device_label;

use super::{LetInForm, Step};
use crate::account::add_phone::view::{NUMBER_WIDTH, heading, note, text};

type Cx<'a> = Context<'a, LetInForm>;

fn problem(why: SharedString, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .debug_selector(|| "let-in-problem".into())
        .text_size(t.text.sm)
        .text_color(t.colors.text_danger)
        .child(why)
        .into_any_element()
}

impl LetInForm {
    /// Which device asks, from where, and into which account it gets.
    fn request_card(&self, seen: &PhoneSeen, cx: &Cx) -> AnyElement {
        let t = Theme::of(cx);
        let ip = UserText::new(seen.ip.clone()).0;
        let address = Text::new(Key::LetInAddress).arg("ip", ip.clone());
        let account = Text::new(Key::LetInAccount)
            .arg("username", self.username.clone())
            .arg(
                "server",
                streamer::server_text(&self.server, &self.server, cx),
            );
        div()
            .debug_selector(|| "let-in-request".into())
            .w_full()
            .flex()
            .flex_col()
            .gap(t.space.s1)
            .p(t.space.s3)
            .rounded(t.radius.md)
            .bg(t.colors.bg_secondary)
            .child(device_text(device_label(&seen.device)))
            .child(note(streamer::cover_in(address.resolve(), &ip, cx), cx))
            .child(note(account.resolve(), cx))
            .into_any_element()
    }

    fn number_step(&self, seen: &PhoneSeen, cx: &Cx) -> Vec<AnyElement> {
        let t = Theme::of(cx);
        // Whoever sent the code to this phone is not in front of it.
        let warning = if seen.same_address {
            Key::LetInWarning
        } else {
            Key::LetInWarningFar
        };
        vec![
            self.request_card(seen, cx),
            note(text(Key::LetInNumber), cx).into_any_element(),
            div()
                .debug_selector(|| "let-in-number".into())
                .w(px(NUMBER_WIDTH))
                .child(self.number.render("let-in-number".into()))
                .into_any_element(),
            div()
                .debug_selector(|| "let-in-warning".into())
                .text_size(t.text.sm)
                .text_color(t.colors.text_warning)
                .child(text(warning))
                .into_any_element(),
        ]
    }

    /// The way on, if there is one, and the way out.
    fn buttons(&self, cx: &Cx) -> AnyElement {
        let me = cx.entity().downgrade();
        let next = match self.step {
            Step::Number(_) => Some(Key::LetInApprove),
            Step::Over(_) => Some(Key::ScanAgain),
            Step::Checking | Step::Finishing => None,
        };
        let next = next.map(|key| {
            let (me, again) = (me.clone(), key == Key::ScanAgain);
            let button = Button::new("let-in-go", ButtonKind::Primary, Text::new(key))
                .loading(self.busy)
                .disabled(self.busy)
                .on_click(move |window, cx| {
                    me.update(cx, |this, cx| {
                        if again {
                            this.scan_again(window, cx);
                        } else {
                            this.submit(window, cx);
                        }
                    })
                    .ok();
                });
            div().debug_selector(|| "let-in-go".into()).child(button)
        });
        let out = match self.step {
            Step::Checking | Step::Number(_) => Key::Cancel,
            Step::Finishing | Step::Over(_) => Key::AccountSecurityClose,
        };
        let out = Button::new("let-in-close", ButtonKind::Secondary, Text::new(out)).on_click(
            move |window, cx| {
                me.update(cx, |this, cx| this.close(window, cx)).ok();
            },
        );
        div()
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .children(next)
            .child(div().debug_selector(|| "let-in-close".into()).child(out))
            .into_any_element()
    }
}

impl Render for LetInForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let waiting = |key: Key, name: &'static str| {
            vec![
                note(text(key), cx)
                    .debug_selector(move || name.into())
                    .into_any_element(),
            ]
        };
        let mut parts = vec![heading(Key::LetInTitle, cx)];
        parts.extend(match &self.step {
            Step::Checking => waiting(Key::LetInChecking, "let-in-checking"),
            Step::Number(seen) => self.number_step(seen, cx),
            Step::Finishing => waiting(Key::LetInFinishing, "let-in-finishing"),
            Step::Over(why) => vec![problem(why.clone(), cx)],
        });
        parts.extend(self.problem.map(|why| problem(text(why), cx)));
        parts.push(self.buttons(cx));
        div()
            .debug_selector(|| "let-in".into())
            .track_focus(&self.focus)
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(10.))
            .children(parts)
    }
}
