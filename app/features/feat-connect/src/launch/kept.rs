//! After the launch opened a tab with what was kept, before the server said
//! a word (D-563): it says when that takes long, and signs in anew when the
//! server refuses the kept sign-in.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AsyncApp, Entity};
use owncord_client::types::SessionId;
use owncord_viewmodel::{KeptSignIn, Refusal, ViewModels};

use super::{Launch, Standing, come_back_to, go_to_sign_in};
use crate::backend::{BackendStep, SignedInfo};
use crate::view::Place;

/// How long a server may take before its tab says that it gives no answer
/// (UI-151).
const SILENT: Duration = Duration::from_secs(3);

impl Launch {
    /// Follows `session` until its server accepted or refused the kept
    /// sign-in, or its tab is gone.
    pub(super) fn follow(self, session: SessionId, cx: &mut App) {
        let servers = self.models.read(cx).servers.clone();
        let waiting = servers.downgrade();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(SILENT).await;
            let _ = waiting.update(cx, |s, cx| {
                if s.waits_long(session) {
                    cx.notify();
                }
            });
        })
        .detach();
        let watch = Rc::new(RefCell::new(None));
        let (own, mut launch) = (Rc::clone(&watch), Some(self));
        let following = cx.observe(&servers, move |servers, cx| {
            let now = servers.read(cx).kept_sign_in(session);
            if now == KeptSignIn::Open {
                return;
            }
            // Dropped, it is not called again.
            own.borrow_mut().take();
            if let Some(launch) = launch.take().filter(|_| now == KeptSignIn::Refused) {
                cx.spawn(async move |cx| launch.renew(session, cx).await)
                    .detach();
            }
        });
        *watch.borrow_mut() = Some(following);
    }

    /// Signs in anew, once: the server refused the kept sign-in of `session`.
    async fn renew(self, session: SessionId, cx: &mut AsyncApp) {
        let step = cx.update(|cx| self.backend.renew(session, cx));
        let result = step.await;
        cx.update(|cx| match result {
            Some(Ok(BackendStep::Connected(info))) => self.replace(session, info, cx),
            _ => self.ask(session, cx),
        });
    }

    /// The new session takes the tab of `old`, and its place in the main
    /// pane. A tab the user closed just now took the new session with it.
    fn replace(&self, old: SessionId, info: SignedInfo, cx: &mut App) {
        if !self.has_tab(old, cx) {
            return;
        }
        let navigator = self.models.read(cx).navigator.clone();
        let n = navigator.read(cx);
        let shown = (n.session() == Some(old)).then(|| n.main_channel());
        let mut place = self.in_tab(info, cx);
        if let Some(channel) = shown {
            place.channel = channel.or(place.channel);
            place.open(&self.models, cx);
        }
        navigator.update(cx, |n, cx| {
            if n.session_ended(old) {
                cx.notify();
            }
        });
        self.settle(Standing::Here(place), cx);
    }

    /// The message that the server waits for the user leads to its tab, or to
    /// the sign-in screen once the tab is closed.
    fn point_to_tab(&self, cx: &mut App) {
        let saved = self.backend.saved_servers();
        let key = Arc::clone(&self.key);
        let to = come_back_to(Arc::clone(&key), &saved);
        let go = move |models: &Entity<ViewModels>, cx: &mut App| match models
            .read(cx)
            .session_of(&key, cx)
        {
            Some(session) => Place {
                session,
                channel: None,
            }
            .open(models, cx),
            None => go_to_sign_in(to.clone(), models, cx),
        };
        self.say(&self.key, &saved, go, cx);
    }

    fn has_tab(&self, session: SessionId, cx: &App) -> bool {
        let servers = self.models.read(cx).servers.read(cx);
        servers.entry(session).is_some()
    }

    /// The remembered password did not help: the tab of `session` asks the
    /// user (UI-46), and a message does while another place is shown.
    fn ask(&self, session: SessionId, cx: &mut App) {
        let servers = self.models.read(cx).servers.clone();
        let left = servers.update(cx, |s, cx| {
            cx.notify();
            s.not_replaced(session)
        });
        match left {
            Some(Refusal::Shown) => {
                let shown = self.models.read(cx).navigator.read(cx).session();
                if shown != Some(session) {
                    self.point_to_tab(cx);
                }
            }
            Some(Refusal::Over) => {
                let models = self.models.clone();
                models.update(cx, |m, cx| m.leave_server(session, cx));
                self.settle(Standing::NeedsUser, cx);
            }
            None => {}
        }
    }
}
