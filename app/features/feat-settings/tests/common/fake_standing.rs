//! The user's own standing without a server.

use std::sync::Mutex;

use owncord_client::moderation::{Answer, ModerationError, ReportReason};
use owncord_client::standing::{MyAppeal, MyReport, OwnAction, Reported, StandingApi};

#[derive(Default)]
struct State {
    history: String,
    appeals: String,
    reports: String,
    fail_reads: bool,
    hold: bool,
    refuse: Option<ModerationError>,
    calls: Vec<String>,
}

/// Lists are the JSON the server would send.
#[derive(Default)]
pub struct FakeStanding(Mutex<State>);

fn list<T: serde::de::DeserializeOwned>(json: &str) -> Vec<T> {
    serde_json::from_str(&format!("[{json}]")).unwrap()
}

impl FakeStanding {
    pub fn history_is(&self, json: &str) {
        self.0.lock().unwrap().history = json.into();
    }

    pub fn appeals_are(&self, json: &str) {
        self.0.lock().unwrap().appeals = json.into();
    }

    pub fn reports_are(&self, json: &str) {
        self.0.lock().unwrap().reports = json.into();
    }

    pub fn fail_reads(&self, fail: bool) {
        self.0.lock().unwrap().fail_reads = fail;
    }

    pub fn refuse(&self, e: Option<ModerationError>) {
        self.0.lock().unwrap().refuse = e;
    }

    /// A change gets no answer.
    pub fn hold(&self) {
        self.0.lock().unwrap().hold = true;
    }

    /// The calls since the last look, sorted: the page reads its lists at
    /// the same time.
    pub fn calls(&self) -> Vec<String> {
        let mut calls = std::mem::take(&mut self.0.lock().unwrap().calls);
        calls.sort();
        calls
    }

    fn read<T: serde::de::DeserializeOwned + Send + 'static>(
        &self,
        call: &str,
        of: impl Fn(&State) -> &String,
    ) -> Answer<'_, Vec<T>> {
        let mut s = self.0.lock().unwrap();
        s.calls.push(call.into());
        let answer = if s.fail_reads {
            Err(ModerationError::Failed)
        } else {
            Ok(list(of(&s)))
        };
        Box::pin(async move { answer })
    }

    fn write(&self, call: String) -> Answer<'_, ()> {
        let mut s = self.0.lock().unwrap();
        s.calls.push(call);
        let (answer, hold) = (s.refuse.map_or(Ok(()), Err), s.hold);
        Box::pin(async move {
            if hold {
                std::future::pending::<()>().await;
            }
            answer
        })
    }
}

impl StandingApi for FakeStanding {
    fn history(&self) -> Answer<'_, Vec<OwnAction>> {
        self.read("history", |s| &s.history)
    }

    fn acknowledge(&self, id: i64) -> Answer<'_, ()> {
        self.write(format!("acknowledge {id}"))
    }

    fn my_appeals(&self) -> Answer<'_, Vec<MyAppeal>> {
        self.read("appeals", |s| &s.appeals)
    }

    fn appeal(&self, id: i64, text: String) -> Answer<'_, ()> {
        self.write(format!("appeal {id} {text}"))
    }

    fn withdraw(&self, id: String) -> Answer<'_, ()> {
        self.write(format!("withdraw {id}"))
    }

    fn my_reports(&self) -> Answer<'_, Vec<MyReport>> {
        self.read("reports", |s| &s.reports)
    }

    fn report(&self, what: Reported, reason: ReportReason, detail: String) -> Answer<'_, ()> {
        self.write(format!("report {what:?} {reason:?} {detail}"))
    }
}
