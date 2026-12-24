//! Account > Security > Add a phone (UI-171): after the password this PC
//! shows a code, the phone that scans it shows a number, and typing that
//! number here signs the phone in, as in the current client (J3vb/OwnCord
//! `Client/src/features/device-sign-in/addPhoneDialog.ts`). Closing the form
//! ends a request that is still open.

#[path = "add_phone_view.rs"]
mod view;

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Context, Entity, SharedString, Subscription, Task, WeakEntity, Window,
};
pub(super) use owncord_client::device_codes::add_phone::AddPhoneApi;
use owncord_client::device_codes::add_phone::{
    AddPhoneError, PhoneCode, PhoneNews, PhoneRequestId, PhoneSeen, is_device_number,
};
use owncord_client::types::SecretString;
use owncord_ui::qr::QrCode;
use owncord_ui::{FieldEvent, Key, Text, TextField};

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
    page: WeakEntity<AccountPage>,
    actions: Rc<dyn SettingsActions>,
    api: Arc<dyn AddPhoneApi>,
    /// The server's address, when no phone can reach it.
    only_here: Option<SharedString>,
    step: Step,
    /// The request of the code shown.
    request: Option<PhoneRequestId>,
    password: TextField,
    number: TextField,
    /// The password or the number is on its way.
    busy: bool,
    problem: Option<Key>,
    /// The number that problem is about: Enter counts as a change too.
    refused: SharedString,
    /// Waits for what the phone does.
    news: Option<Task<()>>,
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

    /// The Add a phone form shown, if any (tests).
    #[must_use]
    pub fn add_phone_form(&self) -> Option<Entity<AddPhoneForm>> {
        match &self.form {
            Some(Form::AddPhone(form)) => Some(form.clone()),
            _ => None,
        }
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
            page,
            actions,
            only_here: api.only_here().map(Into::into),
            api,
            step: Step::Password,
            request: None,
            password,
            number,
            busy: false,
            problem: None,
            refused: SharedString::default(),
            news: None,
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
        self.tick = matches!(step, Step::Code { .. }).then(|| Self::count_down(cx));
        self.step = step;
        self.problem = None;
        self.number.set_value("", window, cx);
        self.focus(window, cx);
        self.reveal(cx);
    }

    fn reveal(&self, cx: &mut Context<Self>) {
        let page = self.page.clone();
        cx.defer(move |cx| {
            page.update(cx, |page, cx| {
                page.reveal.set(Some(Row::Phone));
                cx.notify();
            })
            .ok();
        });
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

    fn refuse(&mut self, why: Key, cx: &mut Context<Self>) {
        self.problem = Some(why);
        self.refused = self.number.value(cx);
        self.reveal(cx);
    }

    /// The request is over: from the password again, saying `why`.
    fn start_over(&mut self, why: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.request = None;
        self.news = None;
        self.busy = false;
        self.show(Step::Password, window, cx);
        self.problem = Some(why);
    }

    /// Ends a request nobody approved. An approved one is the phone's.
    fn cancel(&mut self, cx: &mut App) {
        let sent = matches!(self.step, Step::Number(_)) && self.busy;
        if let Some(id) = self.request.take()
            && !sent
            && !matches!(self.step, Step::Finishing)
        {
            self.end(id, cx);
        }
    }

    /// Tells the server that nobody needs `id` any more.
    fn end(&self, id: PhoneRequestId, cx: &mut App) {
        end_request(&*self.actions, &self.api, id, cx);
    }

    /// The step's button, or Enter in its field.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        match self.step {
            Step::Password => self.ask_code(window, cx),
            Step::Number(_) => self.approve(window, cx),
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
        let (api, password) = (Arc::clone(&self.api), SecretString::from(typed.to_string()));
        let asked = async move { api.open(password).await };
        let answer = ask_or(&*self.actions, AddPhoneError::Failed, asked, cx);
        let (actions, api) = (Rc::clone(&self.actions), Arc::clone(&self.api));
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
        let Some(qr) = QrCode::new(text.as_str()) else {
            self.end(id, cx);
            return self.refuse(Key::QrSignInNoCode, cx);
        };
        let until = cx.background_executor().now() + lasts;
        self.request = Some(id);
        self.show(Step::Code { qr, until }, window, cx);
        self.wait_for_news(None, window, cx);
    }

    /// Waits until the request moves on from `since`.
    fn wait_for_news(&mut self, since: Option<PhoneNews>, window: &Window, cx: &mut Context<Self>) {
        let Some(id) = self.request.clone() else {
            return;
        };
        let api = Arc::clone(&self.api);
        let asked = async move { api.news(id, since).await };
        let answer = ask_or(&*self.actions, AddPhoneError::Failed, asked, cx);
        self.news = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| this.heard(answer, window, cx))
                .ok();
        }));
    }

    fn heard(
        &mut self,
        answer: Result<PhoneNews, AddPhoneError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match answer {
            Ok(PhoneNews::Scanned(seen)) => {
                self.show(Step::Number(seen.clone()), window, cx);
                self.wait_for_news(Some(PhoneNews::Scanned(seen)), window, cx);
            }
            Ok(PhoneNews::Approved) => {
                self.busy = false;
                self.show(Step::Finishing, window, cx);
                self.wait_for_news(Some(PhoneNews::Approved), window, cx);
            }
            Ok(PhoneNews::SignedIn) => {
                self.request = None;
                let page = self.page.clone();
                window.defer(cx, move |window, cx| {
                    page.update(cx, |page, cx| page.phone_added(window, cx))
                        .ok();
                });
            }
            Err(e) => {
                let why = match (e, &self.step) {
                    (AddPhoneError::Refused, _) => Key::ErrorNotApproved,
                    (AddPhoneError::Over, Step::Code { .. }) => Key::ErrorQrExpired,
                    (AddPhoneError::Over, _) => Key::ErrorQrNumberExpired,
                    _ => Key::AddPhoneFailed,
                };
                // One that cannot be followed any more is not left open.
                if e == AddPhoneError::Failed {
                    self.cancel(cx);
                }
                // The phone may be signed in although that news did not come.
                if matches!(self.step, Step::Finishing) {
                    let page = self.page.clone();
                    window.defer(cx, move |window, cx| {
                        page.update(cx, |page, cx| page.load(Part::Devices, window, cx))
                            .ok();
                    });
                }
                self.start_over(why, window, cx);
            }
        }
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.request.clone() else {
            return;
        };
        let number = self.number.value(cx).trim().to_owned();
        if !is_device_number(&number) {
            return self.refuse(Key::AddPhoneNumberInvalid, cx);
        }
        self.problem = None;
        self.busy = true;
        cx.notify();
        let (api, sent) = (Arc::clone(&self.api), id.clone());
        let asked = async move { api.approve(sent, number).await };
        let answer = ask_or(&*self.actions, AddPhoneError::Failed, asked, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                // The news were faster.
                if this.request != Some(id) || !matches!(this.step, Step::Number(_)) {
                    return;
                }
                this.busy = false;
                match answer {
                    Ok(()) => this.show(Step::Finishing, window, cx),
                    // It may have arrived: the same number can go again.
                    Err(AddPhoneError::RateLimited) => {
                        this.refuse(Key::AccountSecurityTooMany, cx);
                    }
                    Err(AddPhoneError::Over) => {
                        this.start_over(Key::ErrorQrNumberExpired, window, cx);
                    }
                    Err(AddPhoneError::Refused) => {
                        this.start_over(Key::ErrorNotApproved, window, cx);
                    }
                    Err(_) => this.refuse(Key::AddPhoneFailed, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    /// Refuse: not this phone.
    pub fn turn_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy {
            self.cancel(cx);
            self.start_over(Key::ErrorNotApproved, window, cx);
        }
    }
}

fn end_request(
    actions: &dyn SettingsActions,
    api: &Arc<dyn AddPhoneApi>,
    id: PhoneRequestId,
    cx: &mut App,
) {
    let api = Arc::clone(api);
    let told = async move {
        api.cancel(id).await;
        Ok(())
    };
    ask_or(actions, AddPhoneError::Failed, told, cx).detach();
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
