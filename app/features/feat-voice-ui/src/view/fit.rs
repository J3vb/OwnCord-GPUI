//! Where a picture goes in the space for it.

use gpui::{Bounds, Pixels, point, px, size};

use super::surface::Shape;

/// A bar up to this share of the surface is filled with the picture.
const SLIVER: f32 = 0.04;

/// Where a picture of `shape` goes in `bounds`: whole, in the middle.
pub(super) fn fitted(bounds: Bounds<Pixels>, shape: Shape) -> Bounds<Pixels> {
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    #[expect(clippy::cast_precision_loss, reason = "picture sizes are small")]
    let (pw, ph) = (shape.0.max(1) as f32, shape.1.max(1) as f32);
    let k = (w / pw).min(h / ph);
    let (fw, fh) = (pw * k, ph * k);
    // A sliver is the tile's frame and rounding, not another shape.
    let fw = if w - fw < w * SLIVER { w } else { fw };
    let fh = if h - fh < h * SLIVER { h } else { fh };
    Bounds {
        origin: point(
            bounds.origin.x + px((w - fw) / 2.),
            bounds.origin.y + px((h - fh) / 2.),
        ),
        size: size(px(fw), px(fh)),
    }
}

/// Where it goes to fill `bounds`, from the middle.
pub(super) fn filling(bounds: Bounds<Pixels>, shape: Shape) -> Bounds<Pixels> {
    let whole = fitted(bounds, shape).size;
    let k = (bounds.size.width / whole.width).max(bounds.size.height / whole.height);
    let full = size(whole.width * k, whole.height * k);
    Bounds::centered_at(bounds.center(), full)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(w: f32, h: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(10.), px(20.)),
            size: size(px(w), px(h)),
        }
    }

    #[test]
    fn a_picture_is_whole_and_in_the_middle() {
        assert_eq!(fitted(at(320., 180.), Shape(1280, 720)), at(320., 180.));
        let tall = fitted(at(320., 180.), Shape(720, 1280));
        assert_eq!(tall.size, size(px(101.25), px(180.)));
        assert_eq!(tall.origin.x, px(10. + (320. - 101.25) / 2.));
        // Rounding of the copy's size leaves no bar.
        assert_eq!(fitted(at(320., 180.), Shape(320, 179)), at(320., 180.));
    }

    #[test]
    fn a_picture_that_fills_loses_its_edges_and_not_its_shape() {
        let wide = filling(at(320., 180.), Shape(720, 720));
        assert_eq!(wide.size, size(px(320.), px(320.)));
        assert_eq!(wide.center(), at(320., 180.).center());
        assert_eq!(filling(at(320., 180.), Shape(1280, 720)), at(320., 180.));
    }
}
