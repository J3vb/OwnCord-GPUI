//! Opening and closing the media window.

use std::rc::Rc;

use gpui::{App, AppContext as _, Context, Entity, Window};
use owncord_ui::dialog::present;

use super::super::shell::ServerShell;
use super::MediaWindow;

impl ServerShell {
    /// Opens the media window for the channel on screen, or closes it.
    pub(crate) fn toggle_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_media(window, cx) {
            return;
        }
        let Some(place) = self.open.as_ref().map(|o| (o.session, o.channel)) else {
            return;
        };
        self.close_popout(cx);
        self.members_overlay = false;
        let parts = (self.models.clone(), Rc::clone(&self.chat), cx.weak_entity());
        let host = self.overlay.clone();
        let media = cx.new(|cx| MediaWindow::new(parts, &host, place, window, cx));
        cx.observe_release(&media, |_, _, cx| cx.notify()).detach();
        present(&host, &media, window, cx);
        media.read(cx).search.clone().focus(window, cx);
        self.media = Some(media.downgrade());
        cx.notify();
    }

    /// The media window belongs to its channel: it closes when another one
    /// (or none) is on screen.
    pub(crate) fn sync_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(media) = self.open_media() else {
            return;
        };
        let m = media.read(cx);
        if self.open.as_ref().map(|o| (o.session, o.channel)) != Some((m.session, m.channel)) {
            drop(media);
            self.close_media(window, cx);
        }
    }

    pub(crate) fn open_media(&self) -> Option<Entity<MediaWindow>> {
        self.media.as_ref()?.upgrade()
    }

    /// Returns whether it was open.
    fn close_media(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(media) = self.open_media() else {
            return false;
        };
        self.media = None;
        let id = media.entity_id();
        (self.overlay).update(cx, |host, cx| host.close(id, window, cx))
    }

    /// The names of the files the media window lists, `None` while it is
    /// closed (tests).
    pub fn media_names(&self, cx: &App) -> Option<Vec<String>> {
        let media = self.open_media()?;
        Some(media.read(cx).names())
    }
}
