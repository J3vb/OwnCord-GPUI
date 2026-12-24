//! The moderators' queues without a server.

pub mod members;
pub mod standing;

use std::cell::Cell;
use std::future::poll_fn;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use std::time::Duration;

use feat_moderation::{ActRights, ModerationActions};
use gpui::{
    App, AppContext as _, BackgroundExecutor, Context, Entity, IntoElement, Keystroke, Modifiers,
    ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div, px,
    size,
};
use owncord_bridge::Tokio;
use owncord_client::moderation::{
    Act, Answer, AppealDetail, AppealFilter, AppealRow, Decision, ModerationApi, ModerationError,
    Outcome, ReportDetail, ReportFilter, ReportRow, VoiceHalf,
};
use owncord_client::types::{ChannelId, SessionId, UserId};
use owncord_ui::OverlayHost;
use owncord_ui::toast::{self, Toasts};
use owncord_viewmodel::fixtures;

/// `key` goes down: again and again while it is held.
pub fn key_down(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.run_until_parked();
}

/// `key` goes up, which is when a button is clicked with it.
pub fn key_up(vcx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    vcx.run_until_parked();
}

/// `key` is pressed and let go.
pub fn press(vcx: &mut VisualTestContext, key: &'static str) {
    key_down(vcx, key);
    key_up(vcx, key);
}

/// The user of the tests.
pub const ME: i64 = 2;

pub fn user(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

pub fn session(id: u64) -> SessionId {
    SessionId::new(id).unwrap()
}

/// Starts the UI; the calls run on the test's own executor.
pub fn init(cx: &mut TestAppContext) {
    fixtures::shows(session(1));
    owncord_ui::testing::init(cx);
    cx.update(Tokio::for_tests);
}

/// What a test sees and does in its window.
pub trait TestWindow {
    fn vcx(&mut self) -> &mut VisualTestContext;

    fn shows(&mut self, name: &'static str) -> bool {
        self.vcx().run_until_parked();
        self.vcx().debug_bounds(name).is_some()
    }

    /// How many notices the window shows.
    fn toasts(&mut self) -> usize {
        self.vcx().update(|_, cx| toast::shown(cx).len())
    }

    /// Lets `time` pass, for an answer to come.
    fn wait(&mut self, time: Duration) {
        self.vcx().background_executor.advance_clock(time);
        self.vcx().run_until_parked();
    }

    fn click(&mut self, name: &'static str) {
        let vcx = self.vcx();
        vcx.run_until_parked();
        let b = (vcx.debug_bounds(name)).unwrap_or_else(|| panic!("{name} was not drawn"));
        vcx.simulate_click(b.center(), Modifiers::none());
        vcx.run_until_parked();
    }
}

/// How long a fake server takes to answer: no time, unless it is told.
#[derive(Clone, Default)]
pub struct Delay(Option<(Duration, BackgroundExecutor)>);

impl Delay {
    pub fn of(time: Duration, clock: BackgroundExecutor) -> Self {
        Self(Some((time, clock)))
    }

    pub async fn over(self) {
        if let Some((time, clock)) = self.0 {
            clock.timer(time).await;
        }
    }
}

/// The app around the screens: one server for every session, or none.
pub struct One<Api>(pub Option<Arc<Api>>);

/// A window that dialogs open in, over the server `api`.
pub struct DialogWindow<Api> {
    pub api: Arc<Api>,
    pub actions: Rc<One<Api>>,
    pub overlay: Entity<OverlayHost>,
    pub vcx: VisualTestContext,
}

struct Host(Entity<OverlayHost>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toasts = Toasts::global(cx);
        div().size_full().child(self.0.clone()).children(toasts)
    }
}

impl<Api: Default> DialogWindow<Api> {
    pub fn new(cx: &mut TestAppContext) -> Self {
        init(cx);
        let api = Arc::new(Api::default());
        let actions = Rc::new(One(Some(Arc::clone(&api))));
        let size = size(px(900.), px(800.));
        let (host, _, vcx) = owncord_ui::testing::open_window(cx, size, |_, cx| {
            let overlay = cx.new(OverlayHost::new);
            cx.new(|_| Host(overlay))
        });
        let overlay = host.read_with(&vcx, |h, _| h.0.clone());
        Self {
            api,
            actions,
            overlay,
            vcx,
        }
    }
}

impl<Api> TestWindow for DialogWindow<Api> {
    fn vcx(&mut self) -> &mut VisualTestContext {
        &mut self.vcx
    }
}

/// A report in a JSON the server could send; `more` replaces fields.
pub fn report(id: &str, more: &str) -> ReportDetail {
    let mut all: serde_json::Value = serde_json::from_str(
        r#"{"reporter_id":4,"subject_id":9,"target_type":"message","channel_id":7,
            "reason":"harassment","detail":"","state":"open","assignee_id":0,"outcome":"",
            "created_at":"2026-12-05 10:00:00"}"#,
    )
    .unwrap();
    all["id"] = id.into();
    let more: serde_json::Value = serde_json::from_str(more).unwrap();
    for (key, value) in more.as_object().unwrap() {
        all[key] = value.clone();
    }
    serde_json::from_value(all).unwrap()
}

/// An appeal, as [`report`].
pub fn appeal(id: &str, more: &str) -> AppealDetail {
    let mut all: serde_json::Value = serde_json::from_str(
        r#"{"appellant_id":9,"state":"open","assignee_id":0,"decided_by":0,"body":"Please",
            "created_at":"2026-12-05 10:00:00",
            "action":{"id":1,"kind":"ban","actor_id":3,"created_at":"2026-12-04 10:00:00"}}"#,
    )
    .unwrap();
    all["id"] = id.into();
    let more: serde_json::Value = serde_json::from_str(more).unwrap();
    for (key, value) in more.as_object().unwrap() {
        all[key] = value.clone();
    }
    serde_json::from_value(all).unwrap()
}

#[derive(Default)]
struct State {
    reports: Vec<ReportDetail>,
    appeals: Vec<AppealDetail>,
    calls: Vec<String>,
    fail_reads: Option<ModerationError>,
    fail_write: Option<ModerationError>,
    held: bool,
    wakers: Vec<Waker>,
}

/// Holds what [`Self::put`] and [`Self::put_appeal`] gave it.
#[derive(Default)]
pub struct FakeModeration(Mutex<State>);

fn row(r: &ReportDetail) -> ReportRow {
    ReportRow {
        id: r.id.clone(),
        reporter_name: "sam".into(),
        subject_name: "alex".into(),
        target_type: r.target_type,
        reason: r.reason,
        state: r.state,
        assignee_id: r.assignee_id,
        outcome: r.outcome,
        created_at: r.created_at.clone(),
    }
}

fn appeal_row(a: &AppealDetail) -> AppealRow {
    AppealRow {
        id: a.id.clone(),
        appellant_id: a.appellant_id,
        state: a.state,
        assignee_id: a.assignee_id,
        created_at: a.created_at.clone(),
    }
}

impl FakeModeration {
    /// Adds a report or replaces it.
    pub fn put(&self, r: ReportDetail) {
        let mut s = self.0.lock().unwrap();
        match s.reports.iter_mut().find(|old| old.id == r.id) {
            Some(old) => *old = r,
            None => s.reports.push(r),
        }
    }

    /// Adds an appeal or replaces it.
    pub fn put_appeal(&self, a: AppealDetail) {
        let mut s = self.0.lock().unwrap();
        match s.appeals.iter_mut().find(|old| old.id == a.id) {
            Some(old) => *old = a,
            None => s.appeals.push(a),
        }
    }

    pub fn drop_report(&self, id: &str) {
        self.0.lock().unwrap().reports.retain(|r| r.id != id);
    }

    pub fn fail_reads(&self, e: Option<ModerationError>) {
        self.0.lock().unwrap().fail_reads = e;
    }

    pub fn fail_write(&self, e: Option<ModerationError>) {
        self.0.lock().unwrap().fail_write = e;
    }

    /// Answers are worked out at once but wait for [`Self::release`].
    pub fn hold(&self) {
        self.0.lock().unwrap().held = true;
    }

    pub fn release(&self) {
        let mut s = self.0.lock().unwrap();
        s.held = false;
        s.wakers.drain(..).for_each(Waker::wake);
    }

    /// The calls since the last look.
    pub fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap().calls)
    }

    fn answer<T: Send + 'static>(
        &self,
        call: String,
        of: impl FnOnce(&mut State) -> Result<T, ModerationError>,
    ) -> Answer<'_, T> {
        let answer = {
            let mut s = self.0.lock().unwrap();
            s.calls.push(call);
            of(&mut s)
        };
        Box::pin(async move {
            poll_fn(|cx| {
                let mut s = self.0.lock().unwrap();
                if s.held {
                    s.wakers.push(cx.waker().clone());
                    return Poll::Pending;
                }
                Poll::Ready(())
            })
            .await;
            answer
        })
    }

    fn read<T: Send + 'static>(
        &self,
        call: String,
        of: impl FnOnce(&State) -> Option<T>,
    ) -> Answer<'_, T> {
        self.answer(call, |s| match s.fail_reads {
            Some(e) => Err(e),
            None => of(s).ok_or(ModerationError::Gone),
        })
    }

    fn write(&self, call: String) -> Answer<'_, ()> {
        self.answer(call, |s| s.fail_write.map_or(Ok(()), Err))
    }
}

impl ModerationApi for FakeModeration {
    fn reports(&self, filter: ReportFilter) -> Answer<'_, Vec<ReportRow>> {
        use owncord_client::moderation::QueueState as Q;
        self.read(format!("reports {filter:?}"), |s| {
            let shows = |state| match filter {
                ReportFilter::Active => matches!(state, Q::Open | Q::Assigned),
                ReportFilter::Open => state == Q::Open,
                ReportFilter::Assigned => state == Q::Assigned,
                ReportFilter::Closed => !matches!(state, Q::Open | Q::Assigned),
            };
            Some(
                (s.reports.iter())
                    .filter(|r| shows(r.state))
                    .map(row)
                    .collect(),
            )
        })
    }

    fn report(&self, id: String) -> Answer<'_, ReportDetail> {
        self.read(format!("report {id}"), |s| {
            s.reports.iter().find(|r| r.id == id).cloned()
        })
    }

    fn take_report(&self, id: String) -> Answer<'_, ()> {
        self.write(format!("take {id}"))
    }

    fn add_note(&self, id: String, text: String) -> Answer<'_, ()> {
        self.write(format!("note {id} {text}"))
    }

    fn close_report(&self, id: String, outcome: Outcome) -> Answer<'_, ()> {
        self.write(format!("close {id} {outcome:?}"))
    }

    fn act(&self, id: String, act: Act, reason: String) -> Answer<'_, Option<VoiceHalf>> {
        let length = match act {
            Act::TimeOut(seconds) => format!(" {seconds}"),
            _ => String::new(),
        };
        self.answer(format!("act {id} {act:?}{length} {reason}"), |s| {
            s.fail_write.map_or(Ok(Some(VoiceHalf::NotMuted)), Err)
        })
    }

    fn lift_timeout(&self, user: UserId) -> Answer<'_, ()> {
        self.write(format!("lift {}", user.get()))
    }

    fn agree_to_channel(&self, channel: ChannelId) -> Answer<'_, ()> {
        self.write(format!("agree {}", channel.get()))
    }

    fn appeals(&self, filter: AppealFilter) -> Answer<'_, Vec<AppealRow>> {
        use owncord_client::moderation::QueueState as Q;
        self.read(format!("appeals {filter:?}"), |s| {
            let shows = |state| match filter {
                AppealFilter::Active => matches!(state, Q::Open | Q::Assigned),
                AppealFilter::Open => state == Q::Open,
                AppealFilter::Assigned => state == Q::Assigned,
                AppealFilter::Decided => matches!(state, Q::Upheld | Q::Overturned),
            };
            let rows = s.appeals.iter().filter(|a| shows(a.state));
            Some(rows.map(appeal_row).collect())
        })
    }

    fn appeal(&self, id: String) -> Answer<'_, AppealDetail> {
        self.read(format!("appeal {id}"), |s| {
            s.appeals.iter().find(|a| a.id == id).cloned()
        })
    }

    fn take_appeal(&self, id: String) -> Answer<'_, ()> {
        self.write(format!("take appeal {id}"))
    }

    fn decide_appeal(&self, id: String, decision: Decision, note: String) -> Answer<'_, ()> {
        self.write(format!("decide {id} {decision:?} {note}"))
    }
}

/// The app around the center: every session has the same queues.
pub struct Fake(pub Arc<FakeModeration>, pub Cell<ActRights>);

impl ModerationActions for Fake {
    fn api(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn ModerationApi>> {
        fixtures::here(session);
        Some(Arc::clone(&self.0) as Arc<dyn ModerationApi>)
    }

    fn rights(&self, session: SessionId, _: &App) -> ActRights {
        fixtures::here(session);
        self.1.get()
    }
}
