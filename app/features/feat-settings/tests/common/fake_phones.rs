//! Adding a phone without a server.

use std::collections::VecDeque;
use std::future::poll_fn;
use std::sync::Mutex;
use std::task::{Poll, Waker};
use std::time::Duration;

use owncord_client::account::BoxFuture;
use owncord_client::device_codes::QrText;
use owncord_client::device_codes::add_phone::{
    AddPhoneApi, AddPhoneError, PhoneCode, PhoneNews, PhoneRequestId, PhoneSeen,
};
use owncord_client::types::{ExposeSecret as _, SecretString};

type Answer<T> = Result<T, AddPhoneError>;

#[derive(Default)]
struct State {
    calls: Vec<String>,
    codes: u32,
    refuses: Option<AddPhoneError>,
    news: VecDeque<Answer<PhoneNews>>,
    held: bool,
    wakers: Vec<Waker>,
}

/// Records the calls and answers from what it was told.
#[derive(Default)]
pub struct FakePhones {
    only_here: Option<String>,
    too_old: bool,
    state: Mutex<State>,
}

impl FakePhones {
    /// A server that cannot sign a phone in.
    pub fn too_old() -> Self {
        Self {
            too_old: true,
            ..Self::default()
        }
    }

    /// A server only this PC can reach, at `host`.
    pub fn only_here(host: &str) -> Self {
        Self {
            only_here: Some(host.to_owned()),
            ..Self::default()
        }
    }

    pub fn calls(&self) -> Vec<String> {
        self.state.lock().unwrap().calls.clone()
    }

    /// The next password or number is answered with `e`.
    pub fn refuse(&self, e: AddPhoneError) {
        self.state.lock().unwrap().refuses = Some(e);
    }

    /// What became of the code shown.
    pub fn say(&self, news: Answer<PhoneNews>) {
        let mut s = self.state.lock().unwrap();
        s.news.push_back(news);
        s.wakers.drain(..).for_each(Waker::wake);
    }

    /// A phone scanned the code.
    pub fn scanned(&self) {
        self.say(Ok(PhoneNews::Scanned(PhoneSeen {
            device: "OwnCord-Client/3.1.0".into(),
            ip: "203.0.113.9".into(),
        })));
    }

    /// Answers to a password or a number wait until this is `false`.
    pub fn hold(&self, held: bool) {
        let mut s = self.state.lock().unwrap();
        s.held = held;
        s.wakers.drain(..).for_each(Waker::wake);
    }

    fn call(&self, call: String) {
        self.state.lock().unwrap().calls.push(call);
    }

    async fn until<T>(&self, mut f: impl FnMut(&mut State) -> Option<T>) -> T {
        poll_fn(|cx| {
            let mut s = self.state.lock().unwrap();
            f(&mut s).map_or_else(
                || {
                    s.wakers.push(cx.waker().clone());
                    Poll::Pending
                },
                Poll::Ready,
            )
        })
        .await
    }

    async fn answer(&self) -> Answer<()> {
        self.until(|s| (!s.held).then(|| s.refuses.take().map_or(Ok(()), Err)))
            .await
    }
}

fn plain(id: &PhoneRequestId) -> String {
    let id = format!("{id:?}");
    id.split('"').nth(1).unwrap().to_owned()
}

impl AddPhoneApi for FakePhones {
    fn only_here(&self) -> Option<String> {
        self.only_here.clone()
    }
    fn supported(&self) -> BoxFuture<'_, Answer<bool>> {
        Box::pin(async { Ok(!self.too_old) })
    }
    fn open(&self, password: SecretString) -> BoxFuture<'_, Answer<PhoneCode>> {
        self.call(format!("open {}", password.expose_secret()));
        Box::pin(async {
            self.answer().await?;
            let mut s = self.state.lock().unwrap();
            s.codes += 1;
            Ok(PhoneCode {
                id: PhoneRequestId::new(&format!("r{}", s.codes)).unwrap(),
                text: QrText::for_test("owncord-signin:add?v=1&h=chat.example&c=x"),
                lasts: Duration::from_secs(120),
            })
        })
    }
    fn news(&self, _: PhoneRequestId, _: Option<PhoneNews>) -> BoxFuture<'_, Answer<PhoneNews>> {
        Box::pin(self.until(|s| s.news.pop_front()))
    }
    fn approve(&self, id: PhoneRequestId, number: String) -> BoxFuture<'_, Answer<()>> {
        self.call(format!("approve {} {number}", plain(&id)));
        Box::pin(self.answer())
    }
    fn cancel(&self, id: PhoneRequestId) -> BoxFuture<'_, ()> {
        self.call(format!("cancel {}", plain(&id)));
        Box::pin(async {})
    }
}
