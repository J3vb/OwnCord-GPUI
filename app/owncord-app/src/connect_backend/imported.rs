//! What an import brings beside the servers: how the tabs and the sidebar
//! were arranged, at once, and the text left unsent, at the first sign-in.

use std::sync::{Arc, Mutex, PoisonError};

use gpui::{App, Entity};
use owncord_client::ClientHandle;
use owncord_client::flow::Step;
use owncord_client::import::{Found, ImportTarget};
use owncord_viewmodel::Layout;

use super::ClientConnect;

impl ClientConnect {
    /// An import arranges its servers in `layout`.
    #[must_use]
    pub fn arranging(mut self, layout: &Entity<Layout>) -> Self {
        self.layout = Some(layout.downgrade());
        self
    }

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

    pub(super) fn unsent_there(&self) -> UnsentThere {
        UnsentThere {
            client: self.client.clone(),
            import: self.import.clone(),
            found: Arc::clone(&self.found),
        }
    }
}

/// The text left unsent in the current client.
pub(super) struct UnsentThere {
    client: ClientHandle,
    import: Option<ImportTarget>,
    found: Arc<Mutex<Option<Found>>>,
}

impl UnsentThere {
    /// Adds what waits for the account that just signed in to its own
    /// drafts, and keeps it as they are kept.
    pub(super) fn join(&self, mut step: Step) -> Step {
        if let (Step::Connected(done, _), Some(import)) = (&mut step, &self.import)
            && let Some(user) = done.user
        {
            let found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
            for (channel, draft) in import.take_drafts(found.as_ref(), &done.server, user) {
                if done.drafts.iter().any(|(c, _)| *c == channel) {
                    continue;
                }
                // It fails only for a session that ended meanwhile.
                self.client
                    .keep_draft(done.session, channel, draft.clone())
                    .ok();
                done.drafts.push((channel, draft));
            }
        }
        step
    }
}
