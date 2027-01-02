//! Signing in with the code a signed-in computer shows (UI-170), on a device
//! with a camera: the camera reads it, the user says it is their account, and
//! types the number shown here on the computer. As in the phone app of the
//! current client (J3vb/OwnCord
//! `Client/src/features/device-sign-in/phoneSignInPanel.ts`).

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, Styled as _, WeakEntity, Window, div,
};
use owncord_client::device_codes::scan::{Scanned, ScannedCode};
use owncord_ui::qr::{OpenScanner, ScanFor, Scanner};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText, streamer};

use super::view::{big_number, heading};
use super::{QrSignIn, Shows};
use crate::backend::PhoneStep;
use crate::flow::{Job, Stage};
use crate::view::ConnectView;

impl QrSignIn {
    /// The panel for `code`, which names its own server.
    fn scanned(
        screen: WeakEntity<ConnectView>,
        code: &ScannedCode,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self::new(screen, code.host.clone().into(), cx);
        panel.scanned = true;
        panel
    }

    /// The sign-in ended, and the panel says why.
    fn stop(&mut self, why: Vec<SharedString>, cx: &mut Context<Self>) {
        self.show(Shows::Stopped(why), cx);
    }

    /// What the panel says for a scanned code, from top to bottom.
    pub(super) fn scanned_parts(&self, cx: &App) -> Vec<AnyElement> {
        let about_server = |key: Key, host: &str| {
            let host = streamer::server_text(host, host, cx);
            let text = Text::new(key).arg("server", host).resolve();
            text.into_any_element()
        };
        match &self.shows {
            Shows::Confirm { number, host } => {
                let account = UserText::new(number.username.clone()).0;
                let title = Text::new(Key::ScannedConfirm).arg("username", account);
                vec![
                    heading(title, cx),
                    about_server(Key::ScannedConfirmHint, host),
                ]
            }
            Shows::Number(shown) => vec![
                heading(Text::new(Key::ScannedNumber), cx),
                big_number(shown, cx),
                Text::new(Key::ScannedNumberHint)
                    .resolve()
                    .into_any_element(),
            ],
            Shows::Stopped(why) => vec![
                heading(Text::new(Key::ScannedTitle), cx),
                div()
                    .debug_selector(|| "qr-sign-in-problem".into())
                    .flex()
                    .flex_col()
                    .gap(Theme::of(cx).space.s1)
                    .text_color(Theme::of(cx).colors.text_danger)
                    .children(why.iter().cloned())
                    .into_any_element(),
            ],
            Shows::Nothing | Shows::Code { .. } => vec![
                heading(Text::new(Key::ScannedTitle), cx),
                about_server(Key::ScannedContacting, &self.address),
            ],
        }
    }

    /// What to press to go on, if anything.
    pub(super) fn scanned_button(&self) -> Option<Button> {
        let screen = self.screen.clone();
        let button = match &self.shows {
            Shows::Confirm { .. } => Button::new(
                "qr-sign-in-continue",
                ButtonKind::Primary,
                Text::new(Key::ScannedContinue),
            )
            .on_click(move |window, cx| {
                screen.update(cx, |v, cx| v.go_on_scanned(window, cx)).ok();
            }),
            Shows::Stopped(_) => Button::new(
                "qr-sign-in-again",
                ButtonKind::Secondary,
                Text::new(Key::ScanAgain),
            )
            .on_click(move |window, cx| {
                screen.update(cx, |v, cx| v.open_scan(window, cx)).ok();
            }),
            _ => return None,
        };
        Some(button.large().full_width())
    }

    /// What the button back says.
    pub(super) fn back(&self) -> Key {
        match self.shows {
            Shows::Stopped(_) => Key::QrSignInUsePassword,
            Shows::Number(_) => Key::Cancel,
            _ if self.scanned => Key::Cancel,
            _ => Key::QrSignInUsePassword,
        }
    }
}

impl ConnectView {
    /// Opens the camera, where this device has one to scan with.
    pub fn open_scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.stage() != &Stage::Form || self.sign_in_blocked() || self.scanner().is_some() {
            return;
        }
        let Some(views) = self.backend().scanner() else {
            return;
        };
        self.in_use(cx);
        self.flow.clear_error();
        let wanted = ScanFor {
            code: |scanned| match scanned {
                Scanned::SignsIn(code) => Some(code),
                _ => None,
            },
            other_kind: Key::ScanWrongCode,
            done: Self::scan_done,
        };
        let overlay = self.overlay().clone();
        self.scan = Some(OpenScanner::new(&views, &overlay, wanted, window, cx));
        cx.notify();
    }

    /// The camera, while it is open.
    pub fn scanner(&self) -> Option<Entity<Scanner>> {
        self.scan.as_ref().and_then(OpenScanner::scanner)
    }

    fn scan_done(
        &mut self,
        code: Option<ScannedCode>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(scan) = self.scan.take() {
            let overlay = self.overlay().clone();
            scan.close(&overlay, window, cx);
        }
        if let Some(code) = code {
            self.sign_in_scanned(code, window, cx);
        }
    }

    fn sign_in_scanned(&mut self, code: ScannedCode, window: &mut Window, cx: &mut Context<Self>) {
        self.qr = None;
        if self.leaves_for_open_server(&code.host, cx) || !self.flow.start(Job::Phone) {
            return;
        }
        self.make_room_at(&code.host, cx);
        let screen = cx.entity().downgrade();
        let panel = cx.new(|cx| QrSignIn::scanned(screen, &code, cx));
        window.focus(&panel.focus_handle(cx), cx);
        self.qr = Some(panel);
        let task = self.backend().clone().scanned_code(code, cx);
        self.run(task, window, cx);
    }

    /// Shows what came of a scanned code.
    pub(super) fn scanned_step(
        &mut self,
        panel: &Entity<QrSignIn>,
        step: PhoneStep,
        cx: &mut Context<Self>,
    ) {
        let why = match step {
            // Whoever made the code chose the account: nothing goes on until
            // the user says it is theirs.
            PhoneStep::Confirm { number, host } => {
                return panel.update(cx, |p, cx| p.show(Shows::Confirm { number, host }, cx));
            }
            PhoneStep::Over if matches!(panel.read(cx).shows, Shows::Number(_)) => {
                Key::ErrorQrNumberExpired
            }
            PhoneStep::Over => Key::ScannedUsed,
            // Those are answers to a code shown here.
            PhoneStep::Code { .. } | PhoneStep::Number(_) => Key::ErrorServer,
        };
        self.backend().clone().abandon(cx);
        self.flow.cancel();
        panel.update(cx, |p, cx| p.stop(vec![Text::new(why).resolve()], cx));
    }

    /// The user says it is their account: the number shows, and the wait for
    /// the computer starts.
    fn go_on_scanned(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.qr.clone() else {
            return;
        };
        let Shows::Confirm { number, .. } = &panel.read(cx).shows else {
            return;
        };
        let number = number.clone();
        panel.update(cx, |p, cx| p.show(Shows::Number(number), cx));
        let task = self.backend().clone().wait_for_phone(cx);
        self.run(task, window, cx);
    }

    /// After a step that ended: whether the panel of a scanned code stays.
    /// It waits under a question about the certificate, and it says itself
    /// why the sign-in stopped.
    pub(super) fn scanned_stays(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(panel) = self.qr.clone().filter(|p| p.read(cx).scanned) else {
            return false;
        };
        match self.flow.stage() {
            Stage::Certificate(_) => true,
            Stage::Form if self.flow.error().is_some() => {
                let why = self.flow.error_lines();
                self.flow.clear_error();
                panel.update(cx, |p, cx| p.stop(why, cx));
                true
            }
            Stage::Form => panel.read(cx).stopped().is_some(),
            _ => false,
        }
    }

    /// Something else starts: a scanned code that stopped makes room.
    /// Returns whether there was one.
    pub(crate) fn leave_stopped_scan(&mut self, cx: &mut Context<Self>) -> bool {
        let stopped = self
            .qr
            .as_ref()
            .is_some_and(|p| p.read(cx).stopped().is_some());
        if stopped {
            self.qr = None;
            cx.notify();
        }
        stopped
    }
}
