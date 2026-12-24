//! What an import brings beside the servers: how the tabs and the sidebar
//! were arranged, at once, and the text left unsent, at the first sign-in.

use std::sync::PoisonError;

use gpui::{App, Entity};
use owncord_client::ClientHandle;
use owncord_client::flow::Step;
use owncord_client::import::Found;
use owncord_viewmodel::Layout;

use super::ClientConnect;
use super::import::Import;

impl ClientConnect {
    /// An import arranges its servers in `layout`.
    #[must_use]
    pub fn arranging(mut self, layout: &Entity<Layout>) -> Self {
        self.import.layout = Some(layout.downgrade());
        self
    }
}

impl Import {
    /// Arranges the servers `added` by an import as they were there, and
    /// says whether that changed anything.
    pub(super) fn arrange(
        &self,
        found: &Found,
        here: &[String],
        added: &[String],
        cx: &mut App,
    ) -> bool {
        fn keys(all: &[String]) -> Vec<&str> {
            all.iter().map(|k| &**k).collect()
        }
        let layout = self.layout.as_ref().and_then(gpui::WeakEntity::upgrade);
        layout.is_some_and(|l| {
            l.update(cx, |l, cx| {
                let changed = l.take_over(&found.layout, &keys(here), &keys(added));
                if changed {
                    cx.notify();
                }
                changed
            })
        })
    }

    /// Adds the text left unsent in the current client by the account that
    /// just signed in to its own drafts, and keeps it as they are kept.
    pub(super) fn join_drafts(&self, client: &ClientHandle, mut step: Step) -> Step {
        if let (Step::Connected(done, _), Some(target)) = (&mut step, &self.target)
            && let Some(user) = done.user
        {
            let found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
            for (channel, draft) in target.take_drafts(found.as_ref(), &done.server, user) {
                if done.drafts.iter().any(|(c, _)| *c == channel) {
                    continue;
                }
                // It fails only for a session that ended meanwhile.
                client.keep_draft(done.session, channel, draft.clone()).ok();
                done.drafts.push((channel, draft));
            }
        }
        step
    }
}
