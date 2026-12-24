//! The user's own standing on a server, without one.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use feat_moderation::StandingActions;
use gpui::{App, BackgroundExecutor, Task};
use owncord_client::account::BoxFuture;
use owncord_client::moderation::{Answer, ModerationError, ReportReason};
use owncord_client::standing::{MyAppeal, MyReport, OwnAction, Reported, StandingApi};
use owncord_client::types::SessionId;
use owncord_viewmodel::fixtures;

/// How long a slow answer takes.
pub const SLOW: Duration = Duration::from_secs(5);

#[derive(Default)]
struct State {
    history: String,
    fail_reads: Option<ModerationError>,
    refuse: Option<ModerationError>,
    calls: Vec<String>,
    slow: Option<BackgroundExecutor>,
}

/// The history is the JSON the server would send.
#[derive(Default)]
pub struct FakeStanding(Mutex<State>);

impl FakeStanding {
    pub fn history_is(&self, json: impl Into<String>) {
        self.0.lock().unwrap().history = json.into();
    }

    pub fn fail_reads(&self, e: Option<ModerationError>) {
        self.0.lock().unwrap().fail_reads = e;
    }

    pub fn refuse(&self, e: Option<ModerationError>) {
        self.0.lock().unwrap().refuse = e;
    }

    /// The next answers to a change take [`SLOW`].
    pub fn slow(&self, cx: &gpui::TestAppContext) {
        self.0.lock().unwrap().slow = Some(cx.background_executor.clone());
    }

    /// The calls since the last look.
    pub fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap().calls)
    }

    fn write(&self, call: String) -> Answer<'_, ()> {
        let mut s = self.0.lock().unwrap();
        s.calls.push(call);
        let answer = s.refuse.map_or(Ok(()), Err);
        let slow = s.slow.clone();
        Box::pin(async move {
            if let Some(executor) = slow {
                executor.timer(SLOW).await;
            }
            answer
        })
    }
}

impl StandingApi for FakeStanding {
    fn history(&self) -> Answer<'_, Vec<OwnAction>> {
        let mut s = self.0.lock().unwrap();
        s.calls.push("read".into());
        let answer = match s.fail_reads {
            Some(e) => Err(e),
            None => Ok(serde_json::from_str(&format!("[{}]", s.history)).unwrap()),
        };
        Box::pin(async move { answer })
    }

    fn acknowledge(&self, id: i64) -> Answer<'_, ()> {
        self.write(format!("acknowledge {id}"))
    }

    fn my_appeals(&self) -> Answer<'_, Vec<MyAppeal>> {
        panic!("only the settings page reads appeals")
    }

    fn appeal(&self, _: i64, _: String) -> Answer<'_, ()> {
        panic!("only the settings page appeals")
    }

    fn withdraw(&self, _: String) -> Answer<'_, ()> {
        panic!("only the settings page appeals")
    }

    fn my_reports(&self) -> Answer<'_, Vec<MyReport>> {
        panic!("only the settings page reads reports")
    }

    fn report(&self, what: Reported, reason: ReportReason, detail: String) -> Answer<'_, ()> {
        self.write(format!("report {what:?} {reason:?} {detail}"))
    }
}

/// The app around the screens: one server for every session, or none.
pub struct One(pub RefCell<Option<Arc<FakeStanding>>>);

impl StandingActions for One {
    fn standing(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn StandingApi>> {
        fixtures::here(session);
        Some(self.0.borrow().clone()? as Arc<dyn StandingApi>)
    }

    fn run(&self, work: BoxFuture<'static, ()>, cx: &mut App) -> Task<()> {
        cx.background_executor().spawn(work)
    }
}
