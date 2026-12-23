//! The files of a forum post being written. They are the draft of the forum
//! channel itself (a forum has no message box of its own); the post names
//! them by upload id once all of them are up.

use owncord_proto::{ChannelId, SessionId};

use super::{Status, UploadId, Uploads};

/// Whether a post's files can go out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostFiles {
    /// All uploaded: their ids, in order (none without files).
    Ready(Vec<String>),
    /// Some are still on their way.
    Uploading,
    /// One failed: retry or remove it first.
    Failed,
}

impl Uploads {
    /// The files of the post being written in `forum`. One the server may
    /// have dropped by now goes up again first, except with `again`: a post
    /// without an answer is repeated with the files it named.
    pub fn post_files(&self, session: SessionId, forum: ChannelId, again: bool) -> PostFiles {
        let mut sessions = self.inner.lock();
        let Some(live) = sessions.get_mut(&session) else {
            return PostFiles::Failed;
        };
        let now = live.clock.now_ms();
        let (mut ids, mut stale) = (Vec::new(), Vec::new());
        let mut waiting = false;
        for (id, item) in live.draft(forum) {
            match &item.status {
                Status::Failed(_) => return PostFiles::Failed,
                Status::Waiting | Status::Uploading => waiting = true,
                Status::Done { reply, .. } if again || item.fresh(now) => {
                    ids.push(reply.id.clone());
                }
                Status::Done { reply, .. } => stale.push((id, reply.id.clone())),
            }
        }
        if stale.is_empty() {
            return if waiting {
                PostFiles::Uploading
            } else {
                PostFiles::Ready(ids)
            };
        }
        for (id, old) in stale {
            self.inner.start(session, live, id, Some(old));
        }
        drop(sessions);
        self.inner.tick();
        PostFiles::Uploading
    }

    /// Ends the draft of `forum`: the post went out with its files
    /// (`keep`), or is given up and they are withdrawn from the server.
    /// `skipped` names files the post went out without; those are withdrawn
    /// either way.
    pub fn end_post(&self, session: SessionId, forum: ChannelId, keep: bool, skipped: &[String]) {
        let mut sessions = self.inner.lock();
        let Some(live) = sessions.get_mut(&session) else {
            return;
        };
        let ids: Vec<UploadId> = live.draft(forum).map(|(id, _)| id).collect();
        let mut gone = Vec::new();
        for id in ids {
            if let Some(mut item) = live.items.remove(&id) {
                gone.extend(item.stop());
            }
        }
        gone.retain(|id| !keep || skipped.contains(id));
        self.inner.withdraw(live, gone);
        drop(sessions);
        self.inner.tick();
    }
}
