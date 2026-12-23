//! A YouTube video over the whole screen (D-455): what the player's own full
//! screen button asks for. The player moves from its card to an overlay, and
//! the window fills the screen. The button again or Escape ends it.

use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Window, div,
};
use owncord_services::YouTube;

use super::shell::ServerShell;

/// The overlay while a video fills the screen.
pub(super) struct FullVideo {
    screen: Entity<Screen>,
    /// The window did not fill the screen before the video did.
    toggled: bool,
}

impl FullVideo {
    /// Undoes what this did to the window, not what the platform says of it:
    /// that can still be on its way there.
    fn restore(&self, window: &mut Window) {
        if self.toggled {
            window.toggle_fullscreen();
        }
    }
}

struct Screen;

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        div()
            .debug_selector(|| "video-full-screen".into())
            .w(size.width)
            .h(size.height)
            .bg(gpui::black())
            .children(YouTube::full_screen(cx))
    }
}

impl ServerShell {
    /// Shows or ends the full screen as the player has it.
    pub(super) fn follow_full_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = YouTube::full_screen(cx).is_some();
        if on && self.full_video.is_none() {
            let screen = cx.new(|_| Screen);
            self.overlay.update(cx, |o, cx| {
                let leave = Box::new(|_: &mut Window, cx: &mut gpui::App| {
                    YouTube::leave_full_screen(cx);
                });
                o.push(screen.clone().into(), Some(leave), window, cx);
            });
            let toggled = !window.is_fullscreen();
            if toggled {
                window.toggle_fullscreen();
            }
            self.full_video = Some(FullVideo { screen, toggled });
        } else if !on && let Some(full) = self.full_video.take() {
            self.overlay.update(cx, |o, cx| {
                o.close(full.screen.entity_id(), window, cx);
            });
            full.restore(window);
        }
    }

    /// The server's screen is going away, by signing out or with its window:
    /// the video goes with it.
    pub(super) fn end_video(&mut self, window: gpui::AnyWindowHandle, cx: &mut gpui::App) {
        YouTube::close(cx);
        if let Some(full) = self.full_video.take() {
            // After this update, which may be the window's own.
            cx.defer(move |cx| {
                drop(window.update(cx, |_, window, _| full.restore(window)));
            });
        }
    }
}
