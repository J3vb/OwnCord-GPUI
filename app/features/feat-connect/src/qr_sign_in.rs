//! Signing in by a phone (UI-170): the button under Sign in swaps the form
//! for a code. Once a signed-in phone scanned it, the number the phone asks
//! for takes its place, as in the current client (J3vb/OwnCord
//! `Client/src/features/device-sign-in/signInCodePanel.ts`). Whatever ends
//! it brings the form back, with the reason.

mod view;

use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable, SharedString, Task, WeakEntity,
    Window,
};
use owncord_ui::Key;
use owncord_ui::qr::QrCode;

use crate::backend::{PhoneNumber, PhoneStep};
use crate::flow::{Job, Stage};
use crate::view::ConnectView;

/// How many codes show one after the other while nobody scans one.
pub const MAX_CODES: u8 = 5;

/// What the panel shows.
enum Shows {
    /// A code is on its way.
    Nothing,
    Code {
        qr: QrCode,
        host: String,
        until: Instant,
    },
    Number(PhoneNumber),
}

/// The panel in place of the form.
pub struct QrSignIn {
    screen: WeakEntity<ConnectView>,
    /// The server the codes are for, whatever the form says meanwhile.
    address: SharedString,
    shows: Shows,
    /// The codes shown so far.
    codes: u8,
    focus: FocusHandle,
    /// Counts the code's time down.
    tick: Option<Task<()>>,
}

impl Focusable for QrSignIn {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl QrSignIn {
    fn new(screen: WeakEntity<ConnectView>, address: SharedString, cx: &mut Context<Self>) -> Self {
        Self {
            screen,
            address,
            shows: Shows::Nothing,
            codes: 0,
            focus: cx.focus_handle(),
            tick: None,
        }
    }

    fn show(&mut self, shows: Shows, cx: &mut Context<Self>) {
        self.tick = matches!(shows, Shows::Code { .. }).then(|| Self::count_down(cx));
        self.shows = shows;
        cx.notify();
    }

    fn count_down(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
    }

    /// The number shown, if any (tests).
    pub fn number(&self) -> Option<&str> {
        match &self.shows {
            Shows::Number(shown) => Some(&shown.number),
            _ => None,
        }
    }

    /// The time is up: why that is the end, or `None` for the next code.
    fn end(&self) -> Option<Key> {
        match self.shows {
            Shows::Number(_) => Some(Key::ErrorQrNumberExpired),
            _ if self.codes >= MAX_CODES => Some(Key::ErrorQrExpired),
            _ => None,
        }
    }
}

impl ConnectView {
    /// The button under Sign in.
    pub fn open_qr_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.stage() != &Stage::Form || self.sign_in_blocked() {
            return;
        }
        let address = self.host.value(cx);
        if address.trim().is_empty() {
            self.flow.show_error(Key::HostRequired);
            self.host.focus(window, cx);
            cx.notify();
            return;
        }
        self.in_use(cx);
        if !self.leaves_for_open_server(&address, cx) && self.flow.start(Job::Phone) {
            self.make_room_at(&address, cx);
            self.qr_panel(window, cx);
            let task = self.backend().clone().phone_code(address.trim(), cx);
            self.run(task, window, cx);
        }
    }

    /// The panel shown, if any (tests).
    pub fn qr_sign_in(&self) -> Option<Entity<QrSignIn>> {
        self.qr.clone()
    }

    /// The panel: a question about the certificate closed it.
    fn qr_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<QrSignIn> {
        if let Some(panel) = &self.qr {
            return panel.clone();
        }
        let screen = cx.entity().downgrade();
        let address = self.host.value(cx);
        let panel = cx.new(|cx| QrSignIn::new(screen, address, cx));
        if self.shown {
            window.focus(&panel.focus_handle(cx), cx);
        }
        self.qr = Some(panel.clone());
        panel
    }

    /// Shows what came of the code, and waits for what is next.
    pub(crate) fn phone_step(
        &mut self,
        step: PhoneStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.qr_panel(window, cx);
        let shows = match step {
            PhoneStep::Code { text, host, lasts } => {
                let Some(qr) = QrCode::new(text.as_str()) else {
                    return self.end_phone(Key::QrSignInNoCode, cx);
                };
                panel.update(cx, |p, _| p.codes += 1);
                let until = cx.background_executor().now() + lasts;
                Shows::Code { qr, host, until }
            }
            PhoneStep::Number(number) => Shows::Number(number),
            PhoneStep::Over => {
                if let Some(why) = panel.read(cx).end() {
                    return self.end_phone(why, cx);
                }
                Shows::Nothing
            }
        };
        let backend = self.backend().clone();
        let task = if matches!(shows, Shows::Nothing) {
            let address = panel.read(cx).address.clone();
            backend.phone_code(address.trim(), cx)
        } else {
            backend.wait_for_phone(cx)
        };
        panel.update(cx, |p, cx| p.show(shows, cx));
        self.run(task, window, cx);
    }

    /// Back to the form, which says `why`.
    fn end_phone(&mut self, why: Key, cx: &mut Context<Self>) {
        self.backend().clone().abandon(cx);
        self.flow.cancel();
        self.flow.show_error(why);
    }

    /// After a step: the panel goes once no step of its sign-in runs.
    pub(crate) fn close_qr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.is_busy() || self.qr.take().is_none() {
            return;
        }
        if self.shown && self.flow.stage() == &Stage::Form {
            self.focus_form(window, cx);
        }
    }
}
