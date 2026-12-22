//! B7 in the test harness: once the caret stops blinking, an idle window
//! draws no frame; any change draws again.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::rc::Rc;
use std::time::Duration;

use feat_chat::ChatActions;
use gpui::{App, AppContext as _, TestAppContext, VisualTestContext, px, size};
use owncord_app::metrics;
use owncord_app::shell::AppShell;
use owncord_client::types::{
    ChannelId, MessageId, SearchFailure, SearchPage, SearchRequest, SessionId, WindowKey,
};
use owncord_ui::{DestinationRegistry, Key, Text, Toast, ToastKind};
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

struct NoChat;
impl ChatActions for NoChat {
    fn send_message(
        &self,
        _: SessionId,
        _: ChannelId,
        _: String,
        _: &mut App,
    ) -> Result<(), feat_chat::SendRejected> {
        Ok(())
    }
    fn send_reply(
        &self,
        _: SessionId,
        _: ChannelId,
        _: String,
        _: owncord_client::types::ReplyTo,
        _: &mut App,
    ) -> Result<(), feat_chat::SendRejected> {
        Ok(())
    }
    fn thread_action(
        &self,
        _: SessionId,
        _: owncord_client::types::ThreadAction,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        gpui::Task::ready(None)
    }
    fn set_sidebar_pin(
        &self,
        _: SessionId,
        _: ChannelId,
        _: bool,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        gpui::Task::ready(None)
    }
    fn load_reaction_users(
        &self,
        _: SessionId,
        _: ChannelId,
        _: owncord_client::types::MessageId,
        _: &str,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<Vec<owncord_client::types::ReactionUser>>> {
        gpui::Task::ready(None)
    }
    fn load_thread(
        &self,
        _: SessionId,
        _: ChannelId,
        _: &mut gpui::App,
    ) -> gpui::Task<owncord_client::types::JumpLanding> {
        gpui::Task::ready(owncord_client::types::JumpLanding::Failed)
    }
    fn load_message(
        &self,
        _: SessionId,
        _: ChannelId,
        _: MessageId,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<std::sync::Arc<owncord_client::types::MessageRow>>> {
        gpui::Task::ready(None)
    }
    fn load_pins(
        &self,
        _: SessionId,
        _: ChannelId,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<Vec<std::sync::Arc<owncord_client::types::MessageRow>>>> {
        gpui::Task::ready(None)
    }
    fn retry_message(
        &self,
        _: SessionId,
        _: owncord_client::types::ClientMessageId,
        _: &mut gpui::App,
    ) {
    }
    fn discard_message(
        &self,
        _: SessionId,
        _: owncord_client::types::ClientMessageId,
        _: &mut gpui::App,
    ) {
    }
    fn keep_draft(
        &self,
        _: SessionId,
        _: ChannelId,
        _: owncord_client::types::SavedDraft,
        _: &mut gpui::App,
    ) {
    }
    fn typing(&self, _: SessionId, _: ChannelId, _: &mut gpui::App) {}
    fn read_requests(&self, _: SessionId, _: &mut gpui::App) {}
    fn mark_read(&self, _: SessionId, _: Vec<ChannelId>, _: &mut gpui::App) {}
    fn message_action(
        &self,
        _: SessionId,
        _: ChannelId,
        _: owncord_client::types::MessageId,
        _: owncord_client::types::MessageAction,
        _: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        gpui::Task::ready(None)
    }
    fn load_older(&self, _: SessionId, _: WindowKey, _: &mut App) {}
    fn load_newer(&self, _: SessionId, _: WindowKey, _: &mut App) {}
    fn release_history(&self, _: SessionId, _: WindowKey, _: &mut App) {}
    fn set_presence(
        &self,
        _: SessionId,
        _: Option<owncord_client::types::UserStatus>,
        _: Option<String>,
        _: &mut App,
    ) {
    }
    fn retry_now(&self, _: SessionId, _: &mut App) {}
    fn join_voice(&self, _: SessionId, _: ChannelId, _: &mut App) {}
    fn leave_voice(&self, _: SessionId, _: &mut App) {}
    fn set_voice_control(&self, _: owncord_viewmodel::VoiceControl, _: &mut App) {}
    fn log_out(&self, _: SessionId, _: &mut App) {}
    fn close_server(&self, _: SessionId, _: &mut App) {}
    fn saved_servers(&self) -> Vec<owncord_client::SavedServer> {
        Vec::new()
    }
    fn mark_server_read(&self, _: SessionId, _: &mut App) {}
    fn remove_server(&self, _: SessionId, _: &mut App) {}
    fn trust_certificate(&self, _: SessionId, _: owncord_client::types::PendingCert, _: &mut App) {}
    fn open_dm(&self, _: SessionId, _: owncord_client::types::UserId, _: &mut App) {}
    fn dm_action(&self, _: SessionId, _: feat_chat::DmAction, _: feat_chat::DmDone, _: &mut App) {}
    fn create_group_dm(
        &self,
        _: SessionId,
        _: Vec<owncord_client::types::UserId>,
        _: String,
        _: feat_chat::GroupCreated,
        _: &mut App,
    ) {
    }
    fn accept_request(
        &self,
        _: SessionId,
        _: owncord_client::types::DmRequestId,
        _: feat_chat::RequestAccepted,
        _: &mut App,
    ) {
    }
    fn dismiss_request(
        &self,
        _: SessionId,
        _: owncord_client::types::DmRequestId,
        _: feat_chat::Dismissal,
        _: feat_chat::DmDone,
        _: &mut App,
    ) {
    }
    fn search(
        &self,
        _: SessionId,
        _: SearchRequest,
        _: &mut App,
    ) -> gpui::Task<Result<SearchPage, SearchFailure>> {
        gpui::Task::ready(Err(SearchFailure::Other))
    }
    fn jump_to_message(&self, _: SessionId, _: WindowKey, _: MessageId, _: &mut App) {}
}

/// Advances the clock in 16 ms steps (a 60 Hz display) and returns the
/// frames drawn meanwhile.
fn frames_over(vcx: &mut VisualTestContext, total: Duration) -> u64 {
    let before = metrics::frames();
    let step = Duration::from_millis(16);
    let mut t = Duration::ZERO;
    while t < total {
        vcx.executor().advance_clock(step);
        vcx.run_until_parked();
        t += step;
    }
    metrics::frames() - before
}

#[gpui::test]
fn an_idle_window_draws_no_frames(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let session = SessionId::new(1).unwrap();
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session, 40, cx);
        m
    });
    let mut registry = DestinationRegistry::new();
    cx.update(|cx| feat_chat::register(&mut registry, models.clone(), Rc::new(NoChat), cx));
    let registry = Rc::new(registry);
    let m = models.clone();
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| AppShell::new(m, registry, w, cx))
        });
    vcx.run_until_parked();
    assert!(metrics::frames() > 0, "the window drew");

    // The composer has focus: its caret blinks, then stops after 30 s.
    let blinking = frames_over(&mut vcx, Duration::from_secs(2));
    let _ = frames_over(&mut vcx, Duration::from_secs(30));
    let idle = frames_over(&mut vcx, Duration::from_secs(10));
    eprintln!("frames: {blinking} in 2 s while the caret blinks, {idle} in 10 s idle");
    assert_eq!(idle, 0, "no frames while idle");

    assert!(blinking > 0, "the harness draws dirty windows");

    // A toast that stays draws nothing either (without its fade, which runs
    // on the real clock).
    vcx.update(|_, cx| cx.set_reduce_motion(true));
    let failed = Toast::new(ToastKind::Error, Text::new(Key::DmCreateFailed));
    vcx.update(|_, cx| failed.show(cx));
    vcx.run_until_parked();
    let toast = vcx.debug_bounds("toast").expect("drawn over the shell");
    let bar = vcx.debug_bounds("user-bar").expect("the bottom bar");
    assert!(toast.bottom() < bar.top() && toast.right() < px(1280.));
    let idle = frames_over(&mut vcx, Duration::from_secs(10));
    assert_eq!(idle, 0, "no frames under a toast");

    // A change draws again.
    let before = metrics::frames();
    vcx.simulate_input("x");
    vcx.run_until_parked();
    assert!(metrics::frames() > before);

    // Leaving the server for another one closes what was said about it.
    let other = SessionId::new(2).unwrap();
    let navigator = models.read_with(&vcx, |m, _| m.navigator.clone());
    navigator.update(&mut vcx, |n, cx| {
        n.open_server(other);
        cx.notify();
    });
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| owncord_ui::toast::shown(cx)).is_empty());
}
