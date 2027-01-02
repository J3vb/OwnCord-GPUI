//! The Account page with the row for another device (UI-171).

use std::rc::Rc;
use std::sync::Arc;

use feat_settings::SettingsWindow;
use gpui::{Entity, TestAppContext, VisualTestContext};
use owncord_client::device_codes::add_phone::PhoneNews;
use owncord_viewmodel::{SettingsTab, ViewModels};

use super::fake_phones::FakePhones;
use super::{Fake, click, open_tab};

pub struct PhonePage {
    pub phones: Arc<FakePhones>,
    pub fake: Rc<Fake>,
    pub vcx: VisualTestContext,
    pub models: Entity<ViewModels>,
    pub view: Entity<SettingsWindow>,
}

impl PhonePage {
    pub fn open(cx: &mut TestAppContext, phones: FakePhones) -> Self {
        let (view, fake, mut vcx, models) = super::open(cx);
        let phones = Arc::new(phones);
        fake.account.phones(&phones);
        vcx.update(|window, _| window.activate_window());
        let mut page = Self {
            phones,
            fake,
            vcx,
            models,
            view,
        };
        page.show(SettingsTab::Account);
        page
    }

    pub fn show(&mut self, tab: SettingsTab) {
        open_tab(&mut self.vcx, &self.models, tab);
        self.vcx.run_until_parked();
    }

    pub fn drawn(&mut self, name: &'static str) -> bool {
        self.vcx.run_until_parked();
        self.vcx.debug_bounds(name).is_some()
    }

    pub fn click(&mut self, name: &'static str) {
        click(&mut self.vcx, name);
        self.vcx.run_until_parked();
    }

    pub fn enter(&mut self, text: &str) {
        self.vcx.simulate_input(text);
        self.vcx.simulate_keystrokes("enter");
        self.vcx.run_until_parked();
    }

    /// The device of the request signs in: its `form` goes, and the list of
    /// devices is read again.
    pub fn signs_in(&mut self, form: &'static str) {
        let listings = self.fake.account.listings();
        self.phones.say(Ok(PhoneNews::Approved));
        self.phones.say(Ok(PhoneNews::SignedIn));
        assert!(self.drawn("account-done") && !self.drawn(form));
        assert_eq!(self.fake.account.listings(), listings + 1);
    }

    /// The page goes while the server is busy with a request, and is back
    /// once it answered.
    pub fn leaves_before_the_answer(&mut self) {
        self.show(SettingsTab::Appearance);
        self.phones.hold(false);
        self.vcx.run_until_parked();
    }
}
