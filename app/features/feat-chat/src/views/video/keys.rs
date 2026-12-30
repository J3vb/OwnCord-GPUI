//! The keys of the video that was pressed last, as Chromium has them: Space
//! or Enter plays or pauses it, Left and Right go 1/100 of it back or on,
//! Home and End to its ends, Up and Down turn the sound up or down.

use gpui::{App, FocusHandle, KeyDownEvent, Window};
use owncord_services::clips::{ClipView, Clips};

use super::VideoPlayer;

/// The key context of a player.
pub(super) const CONTEXT: &str = "Video";

/// Of the whole video.
const STEP: f32 = 0.01;
/// Of the full volume.
const LOUDER: f32 = 0.05;

/// Whether the keyboard is on a player, which takes no text.
pub(in crate::views) fn is_at(window: &Window) -> bool {
    (window.context_stack().last()).is_some_and(|c| c.contains(CONTEXT))
}

impl VideoPlayer {
    /// Its keys, while it has the `focus` itself and none of its buttons.
    pub(super) fn on_key(
        &self,
        focus: &FocusHandle,
    ) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
        let (focus, session, place) = (focus.clone(), self.session, self.place);
        let video = self.attachment.clone();
        move |ev, window, cx| {
            if !focus.is_focused(window) || ev.keystroke.modifiers.modified() {
                return;
            }
            let at = match Clips::state(session, &video.id, cx) {
                ClipView::Active { head, .. } => head.fraction(),
                _ => 0.,
            };
            let seek = |to: f32, cx: &mut App| {
                Clips::seek(session, &video.id, to.clamp(0., 1.), cx);
            };
            let louder = |by: f32, cx: &mut App| {
                Clips::set_volume((Clips::volume(cx) + by).clamp(0., 1.), cx);
            };
            match ev.keystroke.key.as_str() {
                // A held key is one press.
                "space" | "enter" if ev.is_held => {}
                "space" | "enter" => Clips::toggle(session, &video, place, cx),
                "left" => seek(at - STEP, cx),
                "right" => seek(at + STEP, cx),
                "home" => seek(0., cx),
                "end" => seek(1., cx),
                "up" => louder(LOUDER, cx),
                "down" => louder(-LOUDER, cx),
                _ => return,
            }
            cx.stop_propagation();
        }
    }
}
