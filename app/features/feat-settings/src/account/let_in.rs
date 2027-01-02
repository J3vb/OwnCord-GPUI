//! Account > Security on a device with a camera (UI-171): it scans the code
//! a new computer shows, and typing the number of that computer here signs
//! it in, as in the phone app of the current client (J3vb/OwnCord
//! `Client/src/features/device-sign-in/approveComputerDialog.ts`). Closing
//! the form ends a request that is still open.

#[path = "let_in_view.rs"]
mod view;

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, SharedString, Subscription, Window,
};
use owncord_client::device_codes::add_phone::{
    AddPhoneError, PhoneNews, PhoneSeen, ScanError, is_device_number,
};
use owncord_client::device_codes::scan::{Scanned, ScannedCode};
use owncord_ui::qr::{OpenScanner, ScanFor, Scanner};
use owncord_ui::{FieldEvent, Key, Text, TextField, UserText, streamer};

use super::request::{Follows, Request, end_request};
use super::{AccountPage, Form, Part, Row};
use crate::ask_or;

/// The title of the row for another device, for the search of the settings.
pub(super) const PHONE_ROW: Key = phone_words(cfg!(target_os = "ios")).0;

/// The title and the button of that row: a device that `scans` lets a computer
/// in, another one shows a code to a phone.
pub(super) const fn phone_words(scans: bool) -> (Key, Key) {
    if scans {
        (Key::LetInTitle, Key::QrScanButton)
    } else {
        (Key::AddPhone, Key::AddPhone)
    }
}

/// Where the form is.
enum Step {
    /// The code is on its way to the server.
    Checking,
    /// This computer asks, and shows a number.
    Number(PhoneSeen),
    /// The number was right; the computer collects its sign-in.
    Finishing,
    /// The request is over, and why.
    Over(SharedString),
}

/// The form under the row.
pub struct LetInForm {
    /// The request of the code scanned.
    request: Request,
    /// The account the computer gets into, and the address of its server.
    username: SharedString,
    server: SharedString,
    step: Step,
    number: TextField,
    /// Has the keyboard while there is nothing to type.
    pub(super) focus: FocusHandle,
    /// The number is on its way.
    busy: bool,
    problem: Option<Key>,
    /// The number that problem is about: Enter counts as a change too.
    refused: SharedString,
    _subscriptions: Vec<Subscription>,
}

impl AccountPage {
    /// Whether the row scans a code here, instead of showing one.
    pub(super) fn scans(&self) -> bool {
        self.actions.scanner().is_some()
    }

    /// The camera, while it is open (tests).
    pub fn scanner(&self) -> Option<Entity<Scanner>> {
        self.scan.as_ref().and_then(OpenScanner::scanner)
    }

    /// What went wrong with letting a computer in, as the form says it
    /// (tests).
    pub fn let_in_problem(&self, cx: &App) -> Option<SharedString> {
        let Some(Form::LetIn(form)) = &self.form else {
            return None;
        };
        let form = form.read(cx);
        match &form.step {
            Step::Over(why) => Some(why.clone()),
            _ => form.problem.map(|why| Text::new(why).resolve()),
        }
    }

    /// The button of the row.
    pub(super) fn open_phone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scans() {
            self.open_scan(window, cx);
        } else {
            self.open_add_phone(window, cx);
        }
    }

    /// Opens the camera in place of the form.
    fn open_scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(views), true) = (self.actions.scanner(), self.phones.is_some()) else {
            return;
        };
        if self.scanner().is_some() {
            return;
        }
        self.close_form(window, cx);
        self.done = None;
        let wanted = ScanFor {
            code: |scanned| match scanned {
                Scanned::LetsIn(code) => Some(code),
                _ => None,
            },
            other_kind: Key::LetInWrongCode,
            done: |this: &mut Self, code, window, cx| {
                this.close_scan(window, cx);
                if let Some(code) = code {
                    this.let_in(code, window, cx);
                }
            },
        };
        self.scan = Some(OpenScanner::new(&views, &self.overlay, wanted, window, cx));
        cx.notify();
    }

    pub(super) fn close_scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(scan) = self.scan.take() {
            scan.close(&self.overlay, window, cx);
        }
    }

    /// Asks the server about `code`, in the form under the row.
    fn let_in(&mut self, code: ScannedCode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.phones.clone() else {
            return;
        };
        let servers = self.models.read(cx).servers.read(cx);
        let entry =
            (servers.entries().iter()).find(|e| e.session.is_some() && e.session == self.session);
        let server = entry.map(|e| SharedString::from(e.key.to_string()));
        let username = UserText::new(self.own_name(cx)).0;
        let (page, actions) = (cx.weak_entity(), Rc::clone(&self.actions));
        let form = cx.new(|cx| {
            let number = TextField::new(Text::new(Key::AddPhoneNumberHint), false, window, cx);
            let mut form = LetInForm {
                request: Request::new(page, actions, api),
                username,
                server: server.unwrap_or_default(),
                step: Step::Checking,
                focus: cx.focus_handle(),
                busy: false,
                problem: None,
                refused: SharedString::default(),
                _subscriptions: vec![
                    number.subscribe(window, cx, LetInForm::typed),
                    cx.on_release(LetInForm::cancel),
                ],
                number,
            };
            form.check(code, window, cx);
            form
        });
        self.open(Form::LetIn(form), window, cx);
    }

    /// The computer is signed in.
    fn computer_let_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_form(window, cx);
        self.finish(Row::Phone, Key::LetInDone, cx);
        self.load(Part::Devices, window, cx);
    }
}

impl LetInForm {
    fn typed(&mut self, event: FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Submit => self.submit(window, cx),
            FieldEvent::Changed => {
                if self.number.value(cx) != self.refused {
                    self.problem = None;
                }
            }
        }
        cx.notify();
    }

    fn check(&mut self, code: ScannedCode, window: &Window, cx: &mut Context<Self>) {
        let asked = {
            let api = Arc::clone(&self.request.api);
            async move { api.scan(code).await }
        };
        let answer = ask_or(&*self.request.actions, ScanError::Failed, asked, cx);
        let (actions, api) = (
            Rc::clone(&self.request.actions),
            Arc::clone(&self.request.api),
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let id = answer.as_ref().ok().map(|(id, _)| id.clone());
            let shown = this.update_in(cx, |this, window, cx| match answer {
                Ok((id, seen)) => {
                    this.request.id = Some(id);
                    this.show(Step::Number(seen.clone()), window, cx);
                    this.wait_for_news(Some(PhoneNews::Scanned(seen)), window, cx);
                }
                Err(e) => this.over(not_taken(&e, cx), window, cx),
            });
            // The form closed meanwhile: nobody will approve this one.
            if let (Err(_), Some(id)) = (shown, id) {
                cx.update(|_, cx| end_request(&*actions, &api, id, cx)).ok();
            }
        })
        .detach();
    }

    /// Shows `step`, all of it in sight.
    fn show(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.step = step;
        self.problem = None;
        if matches!(self.step, Step::Number(_)) {
            self.number.focus(window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
        self.reveal(cx);
    }

    fn refuse(&mut self, why: Key, cx: &mut Context<Self>) {
        self.problem = Some(why);
        self.refused = self.number.value(cx);
        self.reveal(cx);
    }

    /// The request is over: the form says why and offers the camera again.
    fn over(&mut self, why: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.request.forget();
        self.busy = false;
        self.show(Step::Over(why), window, cx);
    }

    /// The button, or Enter in the number's field.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.asks_number() {
            return;
        }
        let number = self.number.value(cx).trim().to_owned();
        if !is_device_number(&number) {
            return self.refuse(Key::LetInNumberInvalid, cx);
        }
        self.problem = None;
        self.busy = true;
        cx.notify();
        self.approve(number, window, cx);
    }

    /// Cancel, and Close: back to the row.
    fn close(&self, window: &Window, cx: &mut App) {
        self.request.on_page(window, cx, AccountPage::close_form);
    }

    /// The camera again.
    fn scan_again(&self, window: &Window, cx: &mut App) {
        self.request.on_page(window, cx, AccountPage::open_scan);
    }
}

impl Follows for LetInForm {
    fn request(&mut self) -> &mut Request {
        &mut self.request
    }

    fn asks_number(&self) -> bool {
        matches!(self.step, Step::Number(_))
    }

    fn finishes(&self) -> bool {
        matches!(self.step, Step::Finishing)
    }

    /// The camera here did that.
    fn scanned(&mut self, _: PhoneSeen, _: &mut Window, _: &mut Context<Self>) {}

    fn show_finishing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        self.show(Step::Finishing, window, cx);
    }

    fn signed_in(page: &mut AccountPage, window: &mut Window, cx: &mut Context<AccountPage>) {
        page.computer_let_in(window, cx);
    }

    fn cancel(&mut self, cx: &mut App) {
        if self.asks_number() {
            self.request.end(cx);
        }
    }

    fn ended(&mut self, why: AddPhoneError, window: &mut Window, cx: &mut Context<Self>) {
        let why = match why {
            AddPhoneError::Over => Key::ErrorQrNumberExpired,
            AddPhoneError::Refused => Key::ErrorNotApproved,
            _ => Key::LetInApproveFailed,
        };
        self.over(Text::new(why).resolve(), window, cx);
    }

    fn answered(
        &mut self,
        answer: Result<(), AddPhoneError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        let why = match answer {
            Ok(()) => return self.show(Step::Finishing, window, cx),
            Err(AddPhoneError::Over) => Key::ErrorQrNumberExpired,
            Err(AddPhoneError::Refused) => Key::ErrorNotApproved,
            // It may have arrived: the same number can go again.
            Err(AddPhoneError::RateLimited) => {
                return self.refuse(Key::AccountSecurityTooMany, cx);
            }
            Err(_) => return self.refuse(Key::LetInApproveFailed, cx),
        };
        self.over(Text::new(why).resolve(), window, cx);
    }
}

/// The line for a code the server did not take.
fn not_taken(e: &ScanError, cx: &App) -> SharedString {
    let key = match e {
        ScanError::Over => Key::LetInUsed,
        ScanError::Refused => Key::ErrorNotApproved,
        ScanError::Failed => Key::LetInFailed,
        ScanError::OtherServer { theirs, mine } => {
            return Text::new(Key::LetInOtherServer)
                .arg("host", streamer::server_text(theirs, theirs, cx))
                .arg("server", streamer::server_text(mine, mine, cx))
                .resolve();
        }
    };
    Text::new(key).resolve()
}
