//! The bars of a recording that is done.

use super::SHOWN;

/// `bars` as [`SHOWN`] of them, each the loudest of those it stands for.
pub(super) fn squeezed(bars: &[f32]) -> Vec<f32> {
    (0..SHOWN)
        .map(|i| {
            let (from, to) = (i * bars.len() / SHOWN, (i + 1) * bars.len() / SHOWN);
            let slice = bars.get(from..to.max(from + 1)).unwrap_or_default();
            slice.iter().fold(0_f32, |top, v| top.max(*v))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_recording_shows_its_loudest_moments() {
        let mut bars = vec![0.1; 64];
        bars[63] = 1.;
        bars[20] = 0.7;
        let shown = squeezed(&bars);
        assert_eq!(shown.len(), SHOWN);
        assert_eq!(shown[47], 1.);
        assert_eq!(shown.iter().filter(|l| **l == 0.7).count(), 1);
    }
}
