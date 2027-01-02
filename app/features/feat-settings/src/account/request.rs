//! The request of a device that gets into the account, as both forms about
//! one follow it (UI-171): a phone that scanned the code shown here, and a
//! computer whose code was scanned here.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Context, Task, WeakEntity, Window};
use owncord_client::device_codes::add_phone::{
    AddPhoneApi, AddPhoneError, PhoneNews, PhoneRequestId, PhoneSeen,
};

use super::{AccountPage, Part, Row};
use crate::{SettingsActions, ask_or};

/// A request, and what following it needs.
pub(super) struct Request {
    pub(super) page: WeakEntity<AccountPage>,
    pub(super) actions: Rc<dyn SettingsActions>,
    pub(super) api: Arc<dyn AddPhoneApi>,
    pub(super) id: Option<PhoneRequestId>,
    /// Waits for what the device does.
    news: Option<Task<()>>,
}

impl Request {
    pub(super) fn new(
        page: WeakEntity<AccountPage>,
        actions: Rc<dyn SettingsActions>,
        api: Arc<dyn AddPhoneApi>,
    ) -> Self {
        Self {
            page,
            actions,
            api,
            id: None,
            news: None,
        }
    }

    /// Follows none any more.
    pub(super) fn forget(&mut self) {
        self.id = None;
        self.news = None;
    }

    /// Ends the one followed.
    pub(super) fn end(&mut self, cx: &mut App) {
        if let Some(id) = self.id.take() {
            end_request(&*self.actions, &self.api, id, cx);
        }
    }

    /// Lets the page do `act` once the form is not in use.
    pub(super) fn on_page(
        &self,
        window: &Window,
        cx: &mut App,
        act: impl FnOnce(&mut AccountPage, &mut Window, &mut Context<AccountPage>) + 'static,
    ) {
        let page = self.page.clone();
        window.defer(cx, move |window, cx| {
            page.update(cx, |page, cx| act(page, window, cx)).ok();
        });
    }

    /// Brings all of the form in sight.
    pub(super) fn reveal(&self, cx: &mut App) {
        let page = self.page.clone();
        cx.defer(move |cx| {
            page.update(cx, |page, cx| {
                page.reveal.set(Some(Row::Phone));
                cx.notify();
            })
            .ok();
        });
    }

    /// The device may be signed in although that news did not come.
    pub(super) fn reload_devices(&self, window: &Window, cx: &mut App) {
        self.on_page(window, cx, |page, window, cx| {
            page.load(Part::Devices, window, cx);
        });
    }
}

/// A form that follows a [`Request`].
pub(super) trait Follows: Sized + 'static {
    fn request(&mut self) -> &mut Request;

    /// Whether it still waits for the number.
    fn asks_number(&self) -> bool;

    /// Whether the number was right and the device signs in now.
    fn finishes(&self) -> bool;

    /// The device scanned the code: `seen` is what it says of itself.
    fn scanned(&mut self, seen: PhoneSeen, window: &mut Window, cx: &mut Context<Self>);

    fn show_finishing(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// What the page does once the device is signed in.
    fn signed_in(page: &mut AccountPage, window: &mut Window, cx: &mut Context<AccountPage>);

    /// Ends a request nobody approved. An approved one is the device's.
    fn cancel(&mut self, cx: &mut App);

    /// The request is over and no longer followed.
    fn ended(&mut self, why: AddPhoneError, window: &mut Window, cx: &mut Context<Self>);

    /// The request moved on, or cannot be followed.
    fn heard(
        &mut self,
        news: Result<PhoneNews, AddPhoneError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match news {
            Ok(PhoneNews::Scanned(seen)) => {
                self.scanned(seen.clone(), window, cx);
                self.wait_for_news(Some(PhoneNews::Scanned(seen)), window, cx);
            }
            Ok(PhoneNews::Approved) => {
                self.show_finishing(window, cx);
                self.wait_for_news(Some(PhoneNews::Approved), window, cx);
            }
            Ok(PhoneNews::SignedIn) => {
                self.request().id = None;
                self.request().on_page(window, cx, Self::signed_in);
            }
            Err(why) => {
                // One that cannot be followed any more is not left open.
                if why == AddPhoneError::Failed {
                    self.cancel(cx);
                }
                if self.finishes() {
                    self.request().reload_devices(window, cx);
                }
                self.ended(why, window, cx);
            }
        }
    }

    /// What the server says about the number, unless the news were faster.
    fn answered(
        &mut self,
        answer: Result<(), AddPhoneError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    /// Draws it again, all of it in sight.
    fn reveal(&mut self, cx: &mut Context<Self>) {
        self.request().reveal(cx);
        cx.notify();
    }

    /// Waits until the request moves on from `since`.
    fn wait_for_news(&mut self, since: Option<PhoneNews>, window: &Window, cx: &mut Context<Self>) {
        let request = self.request();
        let Some(id) = request.id.clone() else {
            return;
        };
        let api = Arc::clone(&request.api);
        let asked = async move { api.news(id, since).await };
        let answer = ask_or(&*request.actions, AddPhoneError::Failed, asked, cx);
        request.news = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| this.heard(answer, window, cx))
                .ok();
        }));
    }

    /// Sends `number`, which lets the device of the request in.
    fn approve(&mut self, number: String, window: &Window, cx: &mut Context<Self>) {
        let request = self.request();
        let Some(id) = request.id.clone() else {
            return;
        };
        let (api, sent) = (Arc::clone(&request.api), id.clone());
        let asked = async move { api.approve(sent, number).await };
        let answer = ask_or(&*request.actions, AddPhoneError::Failed, asked, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                if this.request().id.as_ref() == Some(&id) && this.asks_number() {
                    this.answered(answer, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }
}

/// Tells the server that nobody needs `id` any more.
pub(super) fn end_request(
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
