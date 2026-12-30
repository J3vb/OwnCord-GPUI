//! The life of the media panel: it is one of the channel's pop-outs.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    Styled as _, Window,
};
use owncord_viewmodel::Popout;

use super::super::popout::{card, most_height};
use super::super::shell::ServerShell;
use super::MediaWindow;

impl ServerShell {
    /// Follows the navigator: makes the panel when it opens, with the keyboard
    /// in its search, and drops it when it closes.
    pub(crate) fn sync_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nav = self.models.read(cx).navigator.read(cx);
        let shown = nav.session().zip(nav.popout_channel(Popout::Media));
        let held = (self.media.as_ref()).map(|m| (m.read(cx).session, m.read(cx).channel));
        if shown == held {
            return;
        }
        self.media = shown.map(|place| {
            let parts = (self.models.clone(), Rc::clone(&self.chat), cx.weak_entity());
            let media = cx.new(|cx| MediaWindow::new(parts, place, window, cx));
            media.read(cx).search.clone().focus(window, cx);
            media
        });
        cx.notify();
    }

    pub(crate) fn open_media(&self) -> Option<Entity<MediaWindow>> {
        self.media.clone()
    }

    /// The names of the files the media panel lists, `None` while it is
    /// closed (tests).
    pub fn media_names(&self, cx: &App) -> Option<Vec<String>> {
        Some(self.media.as_ref()?.read(cx).names())
    }
}

/// The channel's files in their pop-out, or `None` while it is closed.
pub(crate) fn media_popout(
    shell: &ServerShell,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> Option<AnyElement> {
    let media = shell.open_media()?;
    let height = most_height(window, cx);
    let card = card(shell, "media-panel", window, cx);
    Some(card.h(height).child(media).into_any_element())
}
