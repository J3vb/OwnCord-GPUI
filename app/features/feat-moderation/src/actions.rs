//! What the moderation of a server asks of the app, one trait per part, and
//! the one way a call of it is made.

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{App, Task};
use owncord_client::account::BoxFuture;
use owncord_client::member_actions::MemberApi;
use owncord_client::moderation::{ModerationApi, ModerationError};
use owncord_client::standing::StandingApi;
use owncord_client::types::SessionId;

/// What the user's own side of moderation asks of the app.
pub trait StandingActions: 'static {
    /// The calls about the user's own standing on `session`; `None` when it
    /// is not signed in.
    fn standing(&self, session: SessionId, cx: &mut App) -> Option<Arc<dyn StandingApi>>;

    /// Runs `work` where the client's calls may run; dropping the task stops
    /// it.
    fn run(&self, work: BoxFuture<'static, ()>, cx: &mut App) -> Task<()>;
}

/// What the Moderation Center asks of the app.
pub trait ModerationActions: StandingActions {
    /// The moderation calls of `session`; `None` when it is not signed in.
    fn api(&self, session: SessionId, cx: &mut App) -> Option<Arc<dyn ModerationApi>>;

    /// The user's rights on `session` that decide which actions show.
    fn rights(&self, session: SessionId, cx: &App) -> ActRights;
}

/// What acting on a member asks of the app.
pub trait MemberActions: StandingActions {
    /// The calls of `session`; `None` when it is not signed in.
    fn members(&self, session: SessionId, cx: &mut App) -> Option<Arc<dyn MemberApi>>;
}

/// What the bar asks of the app.
pub trait NoticeActions: MemberActions {
    /// Whether the user may refuse new accounts on `session`.
    fn may_lock_down(&self, session: SessionId, cx: &App) -> bool;

    /// Opens the server's own page with its newest members.
    fn review_members(&self, session: SessionId, cx: &mut App);
}

/// The user's rights that decide which actions are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ActRights {
    /// Delete messages of others.
    pub remove: bool,
    /// Sign members out.
    pub kick: bool,
    /// Ban members.
    pub ban: bool,
}

/// Makes `call` and brings its answer to the UI thread.
pub(crate) fn ask<T: Send + 'static>(
    actions: &dyn StandingActions,
    call: impl Future<Output = Result<T, ModerationError>> + Send + 'static,
    cx: &mut App,
) -> Task<Result<T, ModerationError>> {
    let slot = Arc::new(Mutex::new(None));
    let put = Arc::clone(&slot);
    let work = actions.run(
        Box::pin(async move {
            let answer = call.await;
            *put.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
        }),
        cx,
    );
    cx.spawn(async move |_| {
        work.await;
        let answer = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
        // Without an answer the app is closing.
        answer.unwrap_or(Err(ModerationError::Failed))
    })
}
