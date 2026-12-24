//! Zoom and pan of the image viewer (UI-22), after the current client's
//! `zoomPan.ts`: the picture fits its stage without being enlarged, which
//! is 100%; zoom runs from 50% to 1000%, one wheel notch changes it by 15%
//! of itself, a key or button by a factor of 1.3, and zooming keeps the
//! point under the pointer in place. A picture larger than the stage pans
//! no further than its edges; a smaller one stays centred.
//!
//! Pure: sizes in logical pixels, offsets from the stage's centre, no GPUI.

/// Least zoom (of the fitted size).
pub const MIN_ZOOM: f32 = 0.5;
/// Most zoom.
pub const MAX_ZOOM: f32 = 10.0;
/// One wheel notch zooms by this share of the current zoom.
pub const WHEEL_STEP: f32 = 0.15;
/// A key or button zooms by this factor.
pub const KEY_STEP: f32 = 1.3;

/// A click on the picture zooms to this.
pub const CLICK_ZOOM: f32 = 3.0;

/// The zoom and pan of the picture on show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomPan {
    zoom: f32,
    x: f32,
    y: f32,
    fitted: (f32, f32),
    stage: (f32, f32),
}

impl Default for ZoomPan {
    fn default() -> Self {
        Self::new()
    }
}

/// `picture` scaled to fit inside `stage` keeping its shape, never larger
/// than itself.
pub fn fit_inside(picture: (f32, f32), stage: (f32, f32)) -> (f32, f32) {
    let (pw, ph) = (picture.0.max(1.0), picture.1.max(1.0));
    let s = (stage.0.max(1.0) / pw).min(stage.1.max(1.0) / ph).min(1.0);
    (pw * s, ph * s)
}

impl ZoomPan {
    /// At 100%, centred, before the picture and stage are known.
    pub fn new() -> Self {
        Self {
            zoom: 1.0,
            x: 0.0,
            y: 0.0,
            fitted: (1.0, 1.0),
            stage: (1.0, 1.0),
        }
    }

    /// Sets the picture's own size and the stage's; keeps the zoom and
    /// brings the offset back inside the new bounds.
    pub fn set_frame(&mut self, picture: (f32, f32), stage: (f32, f32)) {
        self.stage = (stage.0.max(1.0), stage.1.max(1.0));
        self.fitted = fit_inside(picture, self.stage);
        self.clamp();
    }

    /// The zoom, 1.0 being the fitted size.
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// The zoom in whole percent.
    pub fn percent(&self) -> u32 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let p = (self.zoom * 100.0).round().max(0.0) as u32;
        p
    }

    /// The picture's centre from the stage's centre.
    pub fn offset(&self) -> (f32, f32) {
        (self.x, self.y)
    }

    /// The picture's size as drawn.
    pub fn shown(&self) -> (f32, f32) {
        (self.fitted.0 * self.zoom, self.fitted.1 * self.zoom)
    }

    /// Whether zooming in changes anything.
    pub fn can_zoom_in(&self) -> bool {
        self.zoom < MAX_ZOOM
    }

    /// Whether zooming out changes anything.
    pub fn can_zoom_out(&self) -> bool {
        self.zoom > MIN_ZOOM
    }

    /// Whether a drag pans: the picture overflows the stage.
    pub fn can_pan(&self) -> bool {
        let (w, h) = self.shown();
        w > self.stage.0 || h > self.stage.1
    }

    /// Zooms to `zoom` keeping the point `at` (from the stage's centre)
    /// where it is.
    pub fn zoom_at(&mut self, zoom: f32, at: (f32, f32)) {
        if !zoom.is_finite() {
            return;
        }
        let to = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let f = to / self.zoom;
        self.x = at.0 - (at.0 - self.x) * f;
        self.y = at.1 - (at.1 - self.y) * f;
        self.zoom = to;
        self.clamp();
    }

    /// `notches` of the wheel at `at` (fractions from a touchpad): each one
    /// up zooms in by [`WHEEL_STEP`], each one down undoes that.
    pub fn wheel(&mut self, notches: f32, at: (f32, f32)) {
        self.zoom_at(self.zoom * (1.0 + WHEEL_STEP).powf(notches), at);
    }

    /// Zooms in one step about the stage's centre.
    pub fn zoom_in(&mut self) {
        self.zoom_at(self.zoom * KEY_STEP, (0.0, 0.0));
    }

    /// Zooms out one step about the stage's centre.
    pub fn zoom_out(&mut self) {
        self.zoom_at(self.zoom / KEY_STEP, (0.0, 0.0));
    }

    /// Whether the point `at` (from the stage's centre) is on the picture.
    pub fn covers(&self, at: (f32, f32)) -> bool {
        let (w, h) = self.shown();
        (at.0 - self.x).abs() <= w / 2.0 && (at.1 - self.y).abs() <= h / 2.0
    }

    /// A click at `at`: zooms to [`CLICK_ZOOM`] there, or back to the fitted
    /// size when it is zoomed in.
    pub fn click(&mut self, at: (f32, f32)) {
        if self.zoom > 1.0 {
            self.fit();
        } else {
            self.zoom_at(CLICK_ZOOM, at);
        }
    }

    /// Back to the fitted size, centred.
    pub fn fit(&mut self) {
        self.zoom = 1.0;
        self.x = 0.0;
        self.y = 0.0;
    }

    /// Moves the picture by a drag's step.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.x += dx;
        self.y += dy;
        self.clamp();
    }

    fn clamp(&mut self) {
        let (w, h) = self.shown();
        let mx = ((w - self.stage.0) / 2.0).max(0.0);
        let my = ((h - self.stage.1) / 2.0).max(0.0);
        // `+ 0.0` turns a clamped -0.0 into 0.0.
        self.x = self.x.clamp(-mx, mx) + 0.0;
        self.y = self.y.clamp(-my, my) + 0.0;
    }
}

/// The position after stepping `by` from `at` among `len` items, wrapping
/// round as the current client's gallery does; `None` when there are none.
pub fn step(at: usize, by: isize, len: usize) -> Option<usize> {
    let n = isize::try_from(len).ok().filter(|n| *n > 0)?;
    let at = isize::try_from(at).ok()?;
    usize::try_from((at + by).rem_euclid(n)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn view() -> ZoomPan {
        let mut v = ZoomPan::new();
        v.set_frame((4032.0, 3024.0), (800.0, 600.0));
        v
    }

    #[test]
    fn a_picture_fits_its_stage_and_is_never_enlarged() {
        assert_eq!(fit_inside((4032.0, 3024.0), (800.0, 800.0)), (800.0, 600.0));
        assert_eq!(fit_inside((300.0, 200.0), (800.0, 600.0)), (300.0, 200.0));
        assert_eq!(fit_inside((0.0, 0.0), (800.0, 600.0)), (1.0, 1.0));
        assert_eq!(view().shown(), (800.0, 600.0));
        assert_eq!(view().percent(), 100);
    }

    #[test]
    fn zoom_stays_between_its_limits() {
        let mut v = view();
        for _ in 0..40 {
            v.zoom_in();
        }
        assert!(close(v.zoom(), MAX_ZOOM));
        assert!(!v.can_zoom_in());
        for _ in 0..40 {
            v.wheel(-1.0, (100.0, 50.0));
        }
        assert!(close(v.zoom(), MIN_ZOOM));
        assert!(!v.can_zoom_out());
        assert_eq!(v.offset(), (0.0, 0.0), "a smaller picture stays centred");
        v.zoom_at(f32::NAN, (0.0, 0.0));
        assert!(close(v.zoom(), MIN_ZOOM), "a bad zoom changes nothing");
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let mut v = view();
        let at = (200.0, -100.0);
        // The picture point under `at`, in fitted units from its centre.
        let before = (
            (at.0 - v.offset().0) / v.zoom(),
            (at.1 - v.offset().1) / v.zoom(),
        );
        v.zoom_at(2.0, at);
        let after = (
            (at.0 - v.offset().0) / v.zoom(),
            (at.1 - v.offset().1) / v.zoom(),
        );
        assert!(close(before.0, after.0) && close(before.1, after.1));
        assert_eq!(v.offset(), (-200.0, 100.0));
        v.wheel(1.0, at);
        assert!(close(v.zoom(), 2.3));
        assert_eq!(v.percent(), 230);
    }

    #[test]
    fn pan_stops_at_the_pictures_edges() {
        let mut v = view();
        v.pan_by(50.0, 50.0);
        assert_eq!(v.offset(), (0.0, 0.0), "no pan at 100%");
        assert!(!v.can_pan());
        v.zoom_at(2.0, (0.0, 0.0));
        assert!(v.can_pan());
        v.pan_by(1000.0, -1000.0);
        // 1600 x 1200 on 800 x 600: 400 and 300 each way.
        assert_eq!(v.offset(), (400.0, -300.0));
        v.zoom_out();
        let (w, _) = v.shown();
        assert!(v.offset().0 <= (w - 800.0) / 2.0 + 1e-3);
    }

    #[test]
    fn fit_returns_to_the_whole_picture_and_a_new_stage_reclamps() {
        let mut v = view();
        v.zoom_at(3.0, (300.0, 200.0));
        v.fit();
        assert_eq!((v.zoom(), v.offset()), (1.0, (0.0, 0.0)));
        v.zoom_at(2.0, (0.0, 0.0));
        v.pan_by(400.0, 0.0);
        v.set_frame((4032.0, 3024.0), (1600.0, 1200.0));
        assert_eq!(v.shown(), (3200.0, 2400.0));
        assert_eq!(v.offset(), (400.0, 0.0), "still inside the larger bounds");
        v.set_frame((400.0, 300.0), (1600.0, 1200.0));
        assert_eq!(v.offset(), (0.0, 0.0));
    }

    #[test]
    fn a_click_zooms_in_at_the_pointer_and_back() {
        let mut v = view();
        assert!(v.covers((399.0, -299.0)) && !v.covers((401.0, 0.0)));
        v.click((100.0, 0.0));
        assert_eq!((v.percent(), v.offset()), (300, (-200.0, 0.0)));
        v.click((0.0, 0.0));
        assert_eq!((v.percent(), v.offset()), (100, (0.0, 0.0)));
        v.zoom_out();
        v.click((0.0, 0.0));
        assert_eq!(v.percent(), 300, "from a smaller size too");
    }

    #[test]
    fn steps_wrap_round() {
        assert_eq!(step(0, -1, 5), Some(4));
        assert_eq!(step(4, 1, 5), Some(0));
        assert_eq!(step(2, 1, 5), Some(3));
        assert_eq!(step(0, 1, 1), Some(0));
        assert_eq!(step(0, 1, 0), None);
    }
}
