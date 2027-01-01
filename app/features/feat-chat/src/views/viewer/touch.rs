//! Fingers on the picture: a swipe sideways steps to the next one, a swipe up
//! or down closes the viewer, two fingers zoom, and one moves a picture that
//! is larger than its stage.
//!
//! After J3vb/OwnCord `Client/src/lib/ui/zoomPan.ts` (AGPL-3.0).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, PinchEvent, Pixels, Point,
    ScrollEvent, Stateful, TouchPhase, Window, px,
};
use owncord_ui::finger::finger_drags;

use super::ImageViewer;

/// How far sideways a swipe steps, and up or down closes.
const STEPS: Pixels = px(60.);
const CLOSES: Pixels = px(80.);

/// What a swipe over a picture that fits does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Swiped {
    Step(isize),
    Close,
}

/// How far the finger that swipes has come. It has none between two swipes.
#[derive(Debug, Default)]
pub(super) struct Swipe(Option<Point<Pixels>>);

impl Swipe {
    fn moves(&mut self, phase: TouchPhase, by: Point<Pixels>) -> Option<Swiped> {
        match phase {
            TouchPhase::Started => self.0 = Some(by),
            TouchPhase::Moved => {
                if let Some(far) = &mut self.0 {
                    *far += by;
                }
            }
            TouchPhase::Cancelled => self.0 = None,
            TouchPhase::Ended => {
                let far = self.0.take()? + by;
                if far.x.abs() >= STEPS {
                    return Some(Swiped::Step(if far.x < px(0.) { 1 } else { -1 }));
                }
                return (far.y.abs() >= CLOSES).then_some(Swiped::Close);
            }
        }
        None
    }
}

impl ImageViewer {
    pub(super) fn fingers(&self, stage: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        stage
            .on_pinch(cx.listener(Self::on_pinch))
            .when(self.view.can_pan(), |d| d.child(finger_drags()))
    }

    fn on_pinch(&mut self, ev: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let at = self.off_centre(ev.position);
        self.zoom(|v| v.zoom_at(v.zoom() * (1. + ev.delta), at), cx);
    }

    pub(super) fn on_swipe(
        &mut self,
        ev: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.prevent_default();
        let by = ev.delta.pixel_delta(window.line_height());
        match self.swipe.moves(ev.touch_phase, by) {
            Some(Swiped::Step(by)) => self.step(by, cx),
            Some(Swiped::Close) => self.close(window, cx),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    fn swipe(steps: &[(TouchPhase, f32, f32)]) -> Option<Swiped> {
        let mut swipe = Swipe::default();
        steps
            .iter()
            .filter_map(|&(phase, x, y)| swipe.moves(phase, point(px(x), px(y))))
            .last()
    }

    #[test]
    fn a_long_swipe_steps_or_closes() {
        use TouchPhase::{Ended, Moved, Started};
        let to = |x: f32, y: f32| {
            swipe(&[
                (Started, x / 2., y / 2.),
                (Moved, x / 4., y / 4.),
                (Ended, x / 4., y / 4.),
                // It runs on without a finger.
                (Moved, x * 4., y * 4.),
                (Ended, 0., 0.),
            ])
        };
        assert_eq!(to(-60., 0.), Some(Swiped::Step(1)));
        assert_eq!(to(60., 0.), Some(Swiped::Step(-1)));
        assert_eq!(to(56., 0.), None);
        assert_eq!(to(0., -80.), Some(Swiped::Close));
        assert_eq!(to(0., 80.), Some(Swiped::Close));
        assert_eq!(to(0., 76.), None);
    }

    /// Edge case: a second finger or the system takes the swipe away.
    #[test]
    fn a_swipe_that_is_taken_away_does_nothing() {
        use TouchPhase::{Cancelled, Ended, Started};
        assert_eq!(
            swipe(&[(Started, -90., 0.), (Cancelled, 0., 0.), (Ended, 0., 0.)]),
            None
        );
    }
}
