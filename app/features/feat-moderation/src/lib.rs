//! `feat-moderation` (L5): the moderation of a server: the Moderation Center
//! (`docs/design/UI-116.md`) with the reports and appeals, the banned members,
//! the window that deletes a channel's newest messages, the window that
//! reports a message or a file, and the bar with the warnings the user got
//! and the join alarm (`docs/design/UI-119.md`).
//!
//! Never: imports another feature; decides who may do what (the server does,
//! and the screen only leaves out what it would refuse).

mod act_dialog;
mod appeal_view;
pub mod appeals;
mod ban_dialog;
mod banned;
pub mod center;
pub mod member;
mod member_menu;
mod nickname_dialog;
mod notices;
mod page;
mod parts;
mod purge_dialog;
pub mod queue;
mod report_dialog;
mod report_view;
pub mod reports;
pub mod words;

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{App, Task};
use owncord_client::account::BoxFuture;
use owncord_client::moderation::{ModerationApi, ModerationError};
use owncord_client::standing::StandingApi;
use owncord_client::types::SessionId;

pub use act_dialog::ActDialog;
pub use ban_dialog::BanDialog;
pub use banned::BannedList;
pub use center::{Closed, ModerationCenter, Tab};
pub use member::{Member, MemberActions};
pub use member_menu::{member_items, role_items};
pub use nickname_dialog::NicknameDialog;
pub use notices::{NoticeActions, Notices};
pub use page::CenterPage;
pub use purge_dialog::{PurgeDialog, Purged};
pub use report_dialog::ReportDialog;
pub use reports::ActRights;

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

/// Makes `call` and brings its answer to the UI thread.
fn ask<T: Send + 'static>(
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
