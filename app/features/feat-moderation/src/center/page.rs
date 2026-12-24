//! The main pane's place for the Moderation Center: it holds one center while
//! the navigator says it is open and the user may moderate, and none after, so
//! that nothing the center read stays behind.

use std::rc::Rc;

use gpui::{
    Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window,
    div,
};
use owncord_client::types::SessionId;
use owncord_ui::OverlayHost;
use owncord_viewmodel::{Right, ViewModels};

use super::{Closed, ModerationCenter};
use crate::ModerationActions;

/// The place in one shell.
pub struct CenterPage {
    models: Entity<ViewModels>,
    actions: Rc<dyn ModerationActions>,
    overlay: Entity<OverlayHost>,
    open: Option<(SessionId, Entity<ModerationCenter>, Subscription)>,
    _follow: [Subscription; 2],
}

impl CenterPage {
    /// A page that asks on `overlay` before it acts.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn ModerationActions>,
        overlay: Entity<OverlayHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (navigator, members) = (m.navigator.clone(), m.shown_members().clone());
        let follow = [
            cx.observe_in(&navigator, window, |this, _, window, cx| {
                this.follow(window, cx);
            }),
            cx.observe(&members, |this, _, cx| this.follow_rights(cx)),
        ];
        let mut this = Self {
            models,
            actions,
            overlay,
            open: None,
            _follow: follow,
        };
        this.follow(window, cx);
        this
    }

    /// The center that is open.
    pub fn center(&self) -> Option<&Entity<ModerationCenter>> {
        self.open.as_ref().map(|(_, center, _)| center)
    }

    /// Closes the center once the user is known not to moderate any more.
    /// The server tells only moderators when the queues move, so no refused
    /// read would say it.
    fn follow_rights(&mut self, cx: &mut Context<Self>) {
        let Some((session, ..)) = &self.open else {
            return;
        };
        let m = self.models.read(cx);
        let rights = m.known_rights(*session, cx);
        if rights.is_some_and(|r| !r.has(Right::MODERATE_MEMBERS)) {
            let (navigator, session) = (m.navigator.clone(), *session);
            let drafts = m.drafts.clone();
            drafts.update(cx, |d, _| d.drop_notes(session));
            navigator.update(cx, |n, cx| {
                if n.close_moderation() {
                    cx.notify();
                }
            });
        }
    }

    /// Opens or drops the center as the navigator says.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let navigator = self.models.read(cx).navigator.clone();
        let nav = navigator.read(cx);
        let session = nav.session().filter(|_| nav.moderation_open());
        if session == self.open.as_ref().map(|(s, _, _)| *s) {
            return;
        }
        self.open = None;
        cx.notify();
        let Some(session) = session else {
            return;
        };
        let center = ModerationCenter::open(
            session,
            &self.models,
            Rc::clone(&self.actions),
            self.overlay.clone(),
            window,
            cx,
        );
        self.open = center.map(|center| {
            center.update(cx, |c, cx| c.focus(window, cx));
            let closed = cx.subscribe(&center, move |_, _, _: &Closed, cx| {
                navigator.update(cx, |n, cx| {
                    if n.close_moderation() {
                        cx.notify();
                    }
                });
            });
            (session, center, closed)
        });
    }
}

impl Render for CenterPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.center().cloned())
    }
}
