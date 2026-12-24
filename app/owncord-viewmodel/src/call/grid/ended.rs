//! A watched screen whose owner stops sharing keeps its place for a moment:
//! the user reads that it ended, and one that is shared again goes on.

use owncord_client::types::{UserId, VideoSource};

use super::{CallGrid, CallPerson, screen_of};

/// A watched screen whose owner stopped sharing a moment ago.
#[derive(Debug, Clone)]
pub(super) struct Ended {
    pub(super) who: CallPerson,
    /// Which ending of a watched screen this was.
    number: u64,
}

/// A watched screen that ended did not come back.
#[derive(Debug, Clone)]
pub struct StreamEnded {
    /// The screen.
    pub source: VideoSource,
    /// Whose it was.
    pub who: CallPerson,
    /// It had a window of its own.
    pub popped: bool,
}

impl CallGrid {
    /// Notes the watched screens of `before` that their owner no longer
    /// `shares`.
    pub(super) fn note_endings(
        &mut self,
        before: Vec<CallPerson>,
        shares: impl Fn(UserId) -> bool,
    ) {
        self.ended.retain(|e| !shares(e.who.user));
        for who in before {
            if who.live && self.watched.contains(&who.user) && !shares(who.user) {
                self.endings += 1;
                let number = self.endings;
                self.ended.push(Ended { who, number });
            }
        }
    }

    /// Whose the screen `source` was, while it keeps its place after it
    /// ended.
    pub fn ended(&self, source: VideoSource) -> Option<&CallPerson> {
        let ended = self.ended.iter().find(|e| screen_of(e.who.user) == source);
        ended.map(|e| &e.who)
    }

    /// How many watched screens ended so far.
    pub(crate) fn endings(&self) -> u64 {
        self.endings
    }

    /// Lets go of the screen of ending `number`, unless it is shared again.
    pub(crate) fn let_go(&mut self, number: u64) -> Option<StreamEnded> {
        let at = self.ended.iter().position(|e| e.number == number)?;
        let who = self.ended.remove(at).who;
        let source = screen_of(who.user);
        let popped = self.popped(source);
        self.videos.retain(|v| *v != source);
        self.forget_gone();
        Some(StreamEnded {
            source,
            who,
            popped,
        })
    }

    /// Lets go of the screen `source`, if it ended.
    pub(super) fn let_go_of(&mut self, source: VideoSource) {
        let ended = self.ended.iter().find(|e| screen_of(e.who.user) == source);
        if let Some(number) = ended.map(|e| e.number) {
            self.let_go(number);
        }
    }

    /// Forgets what the user chose for videos that are gone. A share is
    /// watched until it ends; the user's word on a camera counts until its
    /// owner leaves.
    pub(super) fn forget_gone(&mut self) {
        let here = |v: &VideoSource| self.videos.contains(v);
        self.pinned.retain(here);
        self.sizes.retain(|v, _| here(v));
        self.shapes.retain(|v, _| here(v));
        self.focus.take_if(|f| !here(&f.on));
        self.popped.retain(here);
        self.watched.retain(|u| here(&screen_of(*u)));
    }
}
