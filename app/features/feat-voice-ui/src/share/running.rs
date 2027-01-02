//! What the user shares now, and what they shared before it.

use gpui::{Context, SharedString};
use owncord_client::types::{ScreenShare, ScreenSource};

use super::{ScreenShares, ShareChoice, Shared};

impl ScreenShares {
    /// What is shared, as the call was asked last.
    pub(crate) fn source(&self) -> Option<ScreenSource> {
        self.shared.as_ref().map(|s| s.share.source)
    }

    /// Shares `source` from now on, also in place of another one.
    pub(super) fn share(
        &mut self,
        source: ScreenSource,
        name: SharedString,
        choice: ShareChoice,
        cx: &mut Context<Self>,
    ) {
        let on = self.on(cx);
        let mut share = choice.share(source, &self.actions.store());
        // Another test mode is for the next share.
        if let Some(now) = self.shared.as_ref().filter(|_| on)
            && now.share.source == source
        {
            share.test = now.share.test;
        }
        let next = Shared {
            share,
            name,
            choice,
        };
        let before = self.shared.replace(next).filter(|_| on);
        match before {
            Some(before) => {
                self.earlier
                    .retain(|s| s.share.source != before.share.source);
                self.earlier.push(before);
            }
            None => self.earlier.clear(),
        }
        self.actions.share_screen(Some(share), choice.sound, cx);
        cx.notify();
    }

    /// The source `picked` does not work, and `kept` is still shared.
    pub(super) fn go_back(
        &mut self,
        picked: ScreenSource,
        kept: ScreenSource,
        cx: &mut Context<Self>,
    ) {
        if self.shared.as_ref().map(|s| s.share.source) == Some(picked)
            && let Some(at) = self.earlier.iter().position(|s| s.share.source == kept)
        {
            self.shared = Some(self.earlier.remove(at));
            // They may have changed while the other one was tried.
            self.follow_settings(cx);
            cx.notify();
        }
    }

    /// Goes on with what is shared in another way.
    pub(super) fn set_choice(&mut self, choice: ShareChoice, cx: &mut Context<Self>) {
        if let Some(Shared { share, name, .. }) = self.shared.clone() {
            self.share(share.source, name, choice, cx);
        }
    }

    /// The pointer and the small copy follow the settings while something is
    /// shared.
    pub(super) fn follow_settings(&mut self, cx: &mut Context<Self>) {
        let on = self.on(cx);
        let Some(Shared { share, choice, .. }) = self.shared.as_ref().filter(|_| on) else {
            return;
        };
        let choice = *choice;
        let now = ScreenShare {
            test: share.test,
            ..choice.share(share.source, &self.actions.store())
        };
        if now != *share {
            self.set_choice(choice, cx);
        }
    }

    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) {
        self.actions.share_screen(None, false, cx);
        self.close_card(cx);
    }
}
