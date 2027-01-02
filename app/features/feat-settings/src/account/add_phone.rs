//! Account > Security > Add a phone (UI-171): after the password this PC
//! shows a code, the phone that scans it shows a number, and typing that
//! number here signs the phone in, as in the current client (J3vb/OwnCord
//! `Client/src/features/device-sign-in/addPhoneDialog.ts`). Closing the form
//! ends a request that is still open.

#[path = "add_phone_view.rs"]
pub(super) mod view;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{App, AppContext as _, Context, SharedString, Subscription, Task, WeakEntity, Window};
pub(super) use owncord_client::device_codes::add_phone::AddPhoneApi;
use owncord_client::device_codes::add_phone::{
    AddPhoneError, PhoneCode, PhoneSeen, is_device_number,
};
use owncord_client::types::SecretString;
use owncord_ui::qr::{self, QrCode};
use owncord_ui::{FieldEvent, Key, Text, TextField};

use super::request::{Follows, Request, end_request};
use super::{AccountPage, Form, Part, Row};
use crate::{SettingsActions, ask_or};

/// Where the form is.
enum Step {
    Password,
    /// A phone can scan the code.
    Code {
        qr: QrCode,
        until: Instant,
    },
    /// One did, and shows a number.
    Number(PhoneSeen),
    /// The number was right; the phone collects its sign-in.
    Finishing,
}

/// The form under the row.
pub struct AddPhoneForm {
    /// The request of the code shown.
    request: Request,
    /// The server's address, when no phone can reach it.
    only_here: Option<SharedString>,
    step: Step,
    password: TextField,
    number: TextField,
    /// The password or the number is on its way.
    busy: bool,
    problem: Option<Key>,
    /// The number that problem is about: Enter counts as a change too.
    refused: SharedString,
    /// Counts the code's time down.
    tick: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl AccountPage {
    /// Asks whether the server can sign a phone in: the row shows only then.
    pub(super) fn find_phones(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.phones = None;
        let Some(phones) = self.api.as_ref().and_then(|a| a.phones()) else {
            return;
        };
        let (api, visit) = (Arc::clone(&phones), self.visit);
        let asked = async move { api.supported().await };
        let answer = ask_or(&*self.actions, AddPhoneError::Failed, asked, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(true) {
                return;
            }
            this.update(cx, |this, cx| {
                if this.visit == visit {
                    this.phones = Some(phones);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The row's button opens the form.
    pub(super) fn open_add_phone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.phones.clone() else {
            return;
        };
        let (page, actions) = (cx.weak_entity(), Rc::clone(&self.actions));
        let form = cx.new(|cx| AddPhoneForm::new(page, actions, api, window, cx));
        self.open(Form::AddPhone(form), window, cx);
    }

    /// The phone is signed in.
    fn phone_added(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_form(window, cx);
        self.finish(Row::Phone, Key::AddPhoneDone, cx);
        self.load(Part::Devices, window, cx);
    }
}

impl AddPhoneForm {
    fn new(
        page: WeakEntity<AccountPage>,
        actions: Rc<dyn SettingsActions>,
        api: Arc<dyn AddPhoneApi>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let password = TextField::new(Text::new(Key::AddPhonePasswordLabel), true, window, cx);
        let number = TextField::new(Text::new(Key::AddPhoneNumberHint), false, window, cx);
        let mut subscriptions: Vec<Subscription> = [&password, &number]
            .map(|f| {
                let field = f.clone();
                f.subscribe(window, cx, move |this: &mut Self, event, window, cx| {
                    match event {
                        FieldEvent::Submit => this.submit(window, cx),
                        FieldEvent::Changed => {
                            let value = field.value(cx);
                            // Clearing a field after a refusal keeps the reason.
                            if !value.is_empty() && value != this.refused {
                                this.problem = None;
                            }
                        }
                    }
                    cx.notify();
                })
            })
            .into();
        // The code is covered while the window is in the background.
        subscriptions.push(cx.observe_window_activation(window, |_, _, cx| cx.notify()));
        subscriptions.push(cx.on_release(Self::cancel));
        Self {
            only_here: api.only_here().map(Into::into),
            request: Request::new(page, actions, api),
            step: Step::Password,
            password,
            number,
            busy: false,
            problem: None,
            refused: SharedString::default(),
            tick: None,
            _subscriptions: subscriptions,
        }
    }

    /// The field of the first step.
    pub(super) fn password_field(&self) -> TextField {
        self.password.clone()
    }

    /// The field of this step takes the keyboard.
    fn focus(&self, window: &mut Window, cx: &mut App) {
        match self.step {
            Step::Password => self.password.focus(window, cx),
            Step::Number(_) => self.number.focus(window, cx),
            Step::Code { .. } | Step::Finishing => {}
        }
    }

    /// Shows `step`, all of it in sight.
    fn show(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.tick = matches!(step, Step::Code { .. }).then(|| qr::count_down(cx));
        self.step = step;
        self.problem = None;
        self.number.set_value("", window, cx);
        self.focus(window, cx);
        self.reveal(cx);
    }

    fn refuse(&mut self, why: Key, cx: &mut Context<Self>) {
        self.problem = Some(why);
        self.refused = self.number.value(cx);
        self.reveal(cx);
    }

    /// The request is over: from the password again, saying `why`.
    fn start_over(&mut self, why: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.request.forget();
        self.busy = false;
        self.show(Step::Password, window, cx);
        self.problem = Some(why);
    }

    /// The step's button, or Enter in its field.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        match self.step {
            Step::Password => self.ask_code(window, cx),
            Step::Number(_) => self.send_number(window, cx),
            Step::Code { .. } | Step::Finishing => {}
        }
    }

    fn ask_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.password.value(cx);
        if self.only_here.is_some() {
            return;
        }
        if typed.is_empty() {
            return self.refuse(Key::AccountSecurityPasswordNeeded, cx);
        }
        self.password.clear_password(window, cx);
        self.problem = None;
        self.busy = true;
        cx.notify();
        let (api, password) = (
            Arc::clone(&self.request.api),
            SecretString::from(typed.to_string()),
        );
        let asked = async move { api.open(password).await };
        let Request { actions, api, .. } = &self.request;
        let (actions, api) = (Rc::clone(actions), Arc::clone(api));
        let answer = ask_or(&*actions, AddPhoneError::Failed, asked, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let id = answer.as_ref().ok().map(|code| code.id.clone());
            let shown = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(code) => this.show_code(code, window, cx),
                    Err(e) => this.refuse(not_opened(e), cx),
                }
            });
            // The form closed meanwhile: nobody sees this code.
            if let (Err(_), Some(id)) = (shown, id) {
                cx.update(|_, cx| end_request(&*actions, &api, id, cx)).ok();
            }
        })
        .detach();
    }

    fn show_code(&mut self, code: PhoneCode, window: &mut Window, cx: &mut Context<Self>) {
        let PhoneCode { id, text, lasts } = code;
        self.request.id = Some(id);
        let Some(qr) = QrCode::new(text.as_str()) else {
            self.request.end(cx);
            return self.refuse(Key::QrSignInNoCode, cx);
        };
        let until = cx.background_executor().now() + lasts;
        self.show(Step::Code { qr, until }, window, cx);
        self.wait_for_news(None, window, cx);
    }

    fn send_number(&mut self, window: &Window, cx: &mut Context<Self>) {
        let number = self.number.value(cx).trim().to_owned();
        if !is_device_number(&number) {
            return self.refuse(Key::AddPhoneNumberInvalid, cx);
        }
        self.problem = None;
        self.busy = true;
        cx.notify();
        self.approve(number, window, cx);
    }

    /// Refuse: not this phone.
    pub fn turn_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy {
            self.cancel(cx);
            self.start_over(Key::ErrorNotApproved, window, cx);
        }
    }
}

impl Follows for AddPhoneForm {
    fn request(&mut self) -> &mut Request {
        &mut self.request
    }

    fn asks_number(&self) -> bool {
        matches!(self.step, Step::Number(_))
    }

    fn finishes(&self) -> bool {
        matches!(self.step, Step::Finishing)
    }

    fn scanned(&mut self, seen: PhoneSeen, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Step::Number(seen), window, cx);
    }

    fn show_finishing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        self.show(Step::Finishing, window, cx);
    }

    fn signed_in(page: &mut AccountPage, window: &mut Window, cx: &mut Context<AccountPage>) {
        page.phone_added(window, cx);
    }

    fn cancel(&mut self, cx: &mut App) {
        let sent = matches!(self.step, Step::Number(_)) && self.busy;
        if !sent && !matches!(self.step, Step::Finishing) {
            self.request.end(cx);
        }
    }

    fn ended(&mut self, why: AddPhoneError, window: &mut Window, cx: &mut Context<Self>) {
        let why = match (why, &self.step) {
            (AddPhoneError::Refused, _) => Key::ErrorNotApproved,
            (AddPhoneError::Over, Step::Code { .. }) => Key::ErrorQrExpired,
            (AddPhoneError::Over, _) => Key::ErrorQrNumberExpired,
            _ => Key::AddPhoneFailed,
        };
        self.start_over(why, window, cx);
    }

    fn answered(
        &mut self,
        answer: Result<(), AddPhoneError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        match answer {
            Ok(()) => self.show(Step::Finishing, window, cx),
            // It may have arrived: the same number can go again.
            Err(AddPhoneError::RateLimited) => self.refuse(Key::AccountSecurityTooMany, cx),
            Err(AddPhoneError::Over) => self.start_over(Key::ErrorQrNumberExpired, window, cx),
            Err(AddPhoneError::Refused) => self.start_over(Key::ErrorNotApproved, window, cx),
            Err(_) => self.refuse(Key::AddPhoneFailed, cx),
        }
    }
}

/// The line for a code that did not come.
fn not_opened(e: AddPhoneError) -> Key {
    match e {
        AddPhoneError::WrongPassword => Key::AccountSecurityWrongPassword,
        AddPhoneError::RateLimited => Key::AccountSecurityTooMany,
        AddPhoneError::Unsupported => Key::ErrorNoPhoneSignIn,
        _ => Key::AddPhoneCodeFailed,
    }
}
