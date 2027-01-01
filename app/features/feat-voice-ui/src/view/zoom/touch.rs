//! Fingers on a picture of the call: two zoom it, one moves it once it is
//! zoomed in, and a double tap shows all of it again.
//!
//! After J3vb/OwnCord `Client/src/lib/ui/zoomPan.ts` (AGPL-3.0).

use gpui::{Context, IntoElement, MouseDownEvent, PinchEvent, TouchPhase, Window};
use owncord_ui::finger;

use super::{PANS, Surface, from_middle};

impl Surface {
    /// Takes the fingers over a picture that a press moves.
    pub(crate) fn fingers(&self) -> Option<impl IntoElement + use<>> {
        let z = self.zooming.as_ref()?;
        (z.zoom.scale > PANS).then(finger::finger_drags)
    }

    pub(crate) fn pinch(&mut self, ev: &PinchEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(z) = self.zooming.as_ref().filter(|_| self.has_picture()) else {
            return;
        };
        cx.stop_propagation();
        if matches!(ev.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            // A sliver of a zoom is none, and one finger could not move it.
            if z.zoom.scale <= PANS {
                self.reset_zoom(window, cx);
            }
            return;
        }
        let at = from_middle(ev.position, z.bounds.get());
        let zoom = z.zoom.closer(1. + ev.delta, at);
        self.set_zoom(zoom, window, cx);
    }

    /// Whether `ev` is the second tap on a picture that is zoomed in, which
    /// shows all of it. No tap on such a picture is a click on the tile.
    pub(super) fn tapped_twice(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tap = finger::is_down(cx) && self.zoomed();
        if let Some(z) = self.zooming.as_mut() {
            z.no_click = tap;
        }
        let twice = tap && ev.click_count == 2;
        if twice {
            self.reset_zoom(window, cx);
        }
        twice
    }
}
