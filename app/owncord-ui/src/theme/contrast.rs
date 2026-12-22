//! Contrast math for text colours the server or the user picks.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0)
//! `Client/src/lib/text/colorContrast.ts` (`contrastRatio`, `mix`,
//! `clampTextColor`), with its test vectors. Channels are 0 to 255, rounded
//! where that file rounds, so both clients pick the same colour.

use gpui::{Hsla, Rgba};

/// Red, green and blue, 0 to 255.
pub(super) type Rgb = [f64; 3];

/// Contrast text needs on every surface it is drawn on.
pub(super) const TEXT_MIN: f64 = 4.5;
/// Lightness step of [`clamp_text`].
const STEP: f64 = 0.005;

/// `color` on the 8-bit grid; alpha is dropped.
pub(super) fn rgb8(color: Hsla) -> Rgb {
    let c: Rgba = color.into();
    [c.r, c.g, c.b].map(|v| (f64::from(v) * 255.).round())
}

/// An opaque colour from 0 to 255 channels.
#[expect(clippy::cast_possible_truncation, reason = "0 to 1 fits f32")]
pub(super) fn from_rgb8([r, g, b]: Rgb) -> Hsla {
    let f = |v: f64| (v / 255.) as f32;
    Rgba {
        r: f(r),
        g: f(g),
        b: f(b),
        a: 1.,
    }
    .into()
}

fn luminance(c: Rgb) -> f64 {
    let [r, g, b] = c.map(|v| {
        let s = v / 255.;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The WCAG contrast ratio, 1 to 21.
pub(super) fn ratio(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `from` moved `weight` (0 to 1) of the way to `to`.
pub(super) fn mix(from: Rgb, to: Rgb, weight: f64) -> Rgb {
    std::array::from_fn(|i| (from[i] + (to[i] - from[i]) * weight).round())
}

/// Whether `color` reads as text on every one of `surfaces`.
pub(super) fn reads(color: Rgb, surfaces: &[Rgb]) -> bool {
    surfaces.iter().all(|s| ratio(color, *s) >= TEXT_MIN)
}

/// `color` as text on `surfaces`: its lightness moves the shortest way until
/// it reads on all of them, hue and saturation stay. `None` when no
/// lightness does.
pub(super) fn clamp_text(color: Rgb, surfaces: &[Rgb]) -> Option<Rgb> {
    if surfaces.is_empty() {
        return None;
    }
    if reads(color, surfaces) {
        return Some(color);
    }
    let (h, s, l) = to_hsl(color);
    (1..=200).find_map(|i| {
        let delta = f64::from(i) * STEP;
        [(l + delta).min(1.), (l - delta).max(0.)]
            .into_iter()
            .map(|l| from_hsl(h, s, l))
            .find(|c| reads(*c, surfaces))
    })
}

fn to_hsl(c: Rgb) -> (f64, f64, f64) {
    let [r, g, b] = c.map(|v| v / 255.);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = f64::midpoint(max, min);
    let d = max - min;
    if d <= 0. {
        return (0., 0., l);
    }
    let s = if l > 0.5 {
        d / (2. - max - min)
    } else {
        d / (max + min)
    };
    let h = if r >= max {
        (g - b) / d + if g < b { 6. } else { 0. }
    } else if g >= max {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    (h / 6., s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
    if s <= 0. {
        return [(l * 255.).round(); 3];
    }
    let q = if l < 0.5 { l * (1. + s) } else { l + s - l * s };
    let p = 2. * l - q;
    [h + 1. / 3., h, h - 1. / 3.].map(|t| {
        let u = t.rem_euclid(1.);
        let v = if u < 1. / 6. {
            p + (q - p) * 6. * u
        } else if u < 0.5 {
            q
        } else if u < 2. / 3. {
            p + (q - p) * (2. / 3. - u) * 6.
        } else {
            p
        };
        (v * 255.).round()
    })
}

/// CSS `saturate(amount)`: 1 leaves `color` as it is, 0 makes it grey.
pub(super) fn saturate(color: Hsla, amount: f64) -> Hsla {
    let [r, g, b] = rgb8(color);
    let grey = 0.213 * r + 0.715 * g + 0.072 * b;
    let out = [r, g, b].map(|v| (grey + (v - grey) * amount).clamp(0., 255.));
    from_rgb8(out).opacity(color.a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(v: u32) -> Rgb {
        rgb8(gpui::rgb(v).into())
    }

    const PRESETS: [u32; 22] = [
        0x1abc9c, 0x2ecc71, 0x3498db, 0x9b59b6, 0xe91e63, 0xf1c40f, 0xe67e22, 0xe74c3c, 0x95a5a6,
        0x607d8b, 0x11806a, 0x1f8b4c, 0x206694, 0x71368a, 0xad1457, 0xc27c0e, 0xa84300, 0x992d22,
        0x979c9f, 0x546e7a, 0xff0000, 0x5865f2,
    ];

    #[test]
    fn ratios_match_the_current_client() {
        assert!((ratio(hex(0), hex(0xffffff)) - 21.).abs() < 1e-5);
        assert!((ratio(hex(0x5865f2), hex(0x313338)) - 2.74).abs() < 0.005);
    }

    #[test]
    fn every_preset_role_colour_reads_and_keeps_its_hue() {
        let themes = [[0x313338, 0x2b2d31], [0xffffff, 0xf2f3f5]].map(|s| s.map(hex));
        for surfaces in themes {
            for preset in PRESETS {
                let input = hex(preset);
                let out = clamp_text(input, &surfaces).unwrap();
                assert!(reads(out, &surfaces), "{preset:06x}");
                let dh = (to_hsl(out).0 - to_hsl(input).0).abs() * 360.;
                assert!(dh.min(360. - dh) < 8., "{preset:06x} moved {dh}");
            }
        }
    }

    #[test]
    fn clamping_moves_only_what_it_must() {
        let dark = [0x313338, 0x2b2d31].map(hex);
        assert_eq!(clamp_text(hex(0x57f287), &dark), Some(hex(0x57f287)));
        // Surfaces either side of mid-grey leave no lightness that reads.
        assert_eq!(
            clamp_text(hex(0xff0000), &[0x404040, 0xc0c0c0].map(hex)),
            None
        );
        assert_eq!(clamp_text(hex(0xff0000), &[]), None);
        let grey = clamp_text(hex(0x808080), &dark).unwrap();
        assert!(grey[0] == grey[1] && grey[1] == grey[2]);
    }

    #[test]
    fn saturation_goes_from_grey_to_the_colour_itself() {
        let orange: Hsla = gpui::rgb(0xff7a45).into();
        assert_eq!(rgb8(saturate(orange, 1.)), hex(0xff7a45));
        let [r, g, b] = rgb8(saturate(orange, 0.));
        assert!(r == g && g == b);
        assert!((saturate(orange.opacity(0.5), 0.3).a - 0.5).abs() < 1e-6);
    }
}
