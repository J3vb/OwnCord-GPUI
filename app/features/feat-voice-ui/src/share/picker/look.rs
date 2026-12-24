//! The picker's list and pictures while it can be seen: both follow the
//! windows.

use std::collections::HashSet;
use std::time::Duration;

use gpui::{App, Context, Task};
use owncord_client::types::{PictureSize, ScreenSource, ShareableScreen};

use super::{Images, LARGE, SMALL, SharePicker};

/// How long the pictures stay before they are taken again.
const FRESH: Duration = Duration::from_secs(2);

impl SharePicker {
    /// Takes pictures of `sources` into `to`, as they come.
    pub(super) fn take(
        &self,
        sources: Vec<ScreenSource>,
        at_least: PictureSize,
        to: fn(&mut Self) -> &mut Images,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let me = cx.entity().downgrade();
        let each = move |source, image, cx: &mut App| {
            me.update(cx, |p, cx| {
                if let Some(old) = to(p).insert(source, image) {
                    cx.drop_image(old, None);
                }
                p.drawn.set(false);
                cx.notify();
            })
            .ok();
        };
        self.actions
            .screen_previews(sources, at_least, Box::new(each), cx)
    }

    /// Keeps the list and the pictures fresh for as long as the picker can be
    /// seen; where the user sees that pictures are taken, one of each is
    /// enough.
    pub(super) fn look(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.sources, Some(Ok(_))) {
            return;
        }
        let once = self.actions.previews_show();
        self.looking = Some(cx.spawn(async move |this, cx| {
            let mut seen = HashSet::new();
            loop {
                let Ok(small) = this.update(cx, |p, cx| p.look_at_all(&mut seen, once, cx)) else {
                    return;
                };
                small.await;
                cx.background_executor().timer(FRESH).await;
                // Behind something, or in a window that is not shown.
                while let Ok(false) = this.read_with(cx, |p, _| p.drawn.get() && !p.hidden) {
                    cx.background_executor().timer(FRESH).await;
                }
                let Ok(read) = this.update(cx, |p, cx| p.actions.shareable_screens(cx)) else {
                    return;
                };
                let sources = read.await;
                let large = this.update(cx, |p, cx| {
                    if let Ok(sources) = sources {
                        p.listed_again(sources, cx);
                    }
                    p.look_at_picked(once, cx)
                });
                let Ok(large) = large else {
                    return;
                };
                large.await;
            }
        }));
    }

    /// The small pictures; `once`: of those not `seen` yet.
    fn look_at_all(
        &self,
        seen: &mut HashSet<ScreenSource>,
        once: bool,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let mut now: Vec<_> = self.all().iter().map(|s| s.source).collect();
        now.retain(|s| seen.insert(*s) || !once);
        if now.is_empty() {
            return Task::ready(());
        }
        self.take(now, SMALL, |p| &mut p.small, cx)
    }

    /// The large picture, unless `once` was enough.
    fn look_at_picked(&self, once: bool, cx: &mut Context<Self>) -> Task<()> {
        match self.picked() {
            Some(picked) if !once => self.take(vec![picked.source], LARGE, |p| &mut p.large, cx),
            _ => Task::ready(()),
        }
    }

    /// The sources a moment later: each keeps its place in the list under the
    /// pointer, new ones come last. When the picked one is gone, nothing is
    /// picked until the user picks again.
    fn listed_again(&mut self, mut now: Vec<ShareableScreen>, cx: &mut Context<Self>) {
        let before: Vec<_> = self.all().iter().map(|s| s.source).collect();
        now.sort_by_key(|s| {
            before
                .iter()
                .position(|b| *b == s.source)
                .unwrap_or(usize::MAX)
        });
        for gone in before
            .iter()
            .filter(|b| now.iter().all(|s| s.source != **b))
        {
            let images = [self.small.remove(gone), self.large.remove(gone)];
            for image in images.into_iter().flatten() {
                cx.drop_image(image, None);
            }
        }
        self.sources = Some(Ok(now));
        self.drawn.set(false);
        cx.notify();
    }
}
