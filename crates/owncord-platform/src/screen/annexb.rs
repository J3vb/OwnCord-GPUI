//! Makes every encoder's H.264 alike: 4-byte start codes (G-650), the headers
//! in front of each keyframe, and nothing a viewer does not need.

/// NAL unit types.
const IDR: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;
/// Slices of a picture: 1 to 5.
const SLICES: std::ops::RangeInclusive<u8> = 1..=IDR;

/// The NAL units of an Annex B stream, without start codes. Bytes in front
/// of the first start code are left out.
fn units(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = start(data).map_or(&[][..], |(_, after)| after);
    std::iter::from_fn(move || {
        while !rest.is_empty() {
            let (unit, after) = match start(rest) {
                Some((before, after)) => (before, after),
                None => (rest, &[][..]),
            };
            rest = after;
            // A unit never ends in a zero: those belong to the next start.
            let end = unit.iter().rposition(|b| *b != 0).map_or(0, |at| at + 1);
            if let Some(unit) = unit.get(..end).filter(|u| !u.is_empty()) {
                return Some(unit);
            }
        }
        None
    })
}

/// What is before and after the first start code.
fn start(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let at = data.windows(3).position(|w| w == [0, 0, 1])?;
    Some((data.get(..at)?, data.get(at + 3..)?))
}

fn kind(unit: &[u8]) -> u8 {
    unit.first().map_or(0, |b| b & 0x1F)
}

/// Rewrites pictures and keeps the headers for the next keyframe.
#[derive(Debug, Default)]
pub(super) struct Rewriter {
    sps: Vec<u8>,
    pps: Vec<u8>,
}

impl Rewriter {
    /// Takes headers the encoder gives apart from its pictures.
    pub(super) fn headers(&mut self, data: &[u8]) {
        for unit in units(data) {
            self.keep(unit);
        }
    }

    fn keep(&mut self, unit: &[u8]) {
        match kind(unit) {
            SPS => self.sps = unit.to_vec(),
            PPS => self.pps = unit.to_vec(),
            _ => {}
        }
    }

    /// One picture, and whether it is a keyframe. `None` when there is no
    /// picture in it, or a keyframe without headers, which nobody can show.
    pub(super) fn picture(&mut self, data: &[u8]) -> Option<(Vec<u8>, bool)> {
        self.headers(data);
        let slices: Vec<_> = units(data).filter(|u| SLICES.contains(&kind(u))).collect();
        let key = slices.iter().any(|u| kind(u) == IDR);
        if slices.is_empty() || (key && (self.sps.is_empty() || self.pps.is_empty())) {
            return None;
        }
        let mut out = Vec::with_capacity(data.len() + self.sps.len() + self.pps.len() + 16);
        let mut put = |unit: &[u8]| {
            out.extend([0, 0, 0, 1]);
            out.extend(unit);
        };
        if key {
            put(&self.sps);
            put(&self.pps);
        }
        slices.into_iter().for_each(&mut put);
        Some((out, key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUD: &[u8] = &[9, 0xF0];
    const SEI: &[u8] = &[6, 1, 1, 0x80];
    const FILLER: &[u8] = &[12, 0xFF, 0x80];
    const HEAD: &[u8] = &[0x67, 100, 0, 42];
    const PARAMS: &[u8] = &[0x68, 0xEE];
    const KEY: &[u8] = &[0x65, 0x88, 0, 0, 3, 1];
    const DELTA: &[u8] = &[0x41, 0x9A, 7];

    fn stream(code: &[u8], units: &[&[u8]]) -> Vec<u8> {
        units.iter().flat_map(|u| [code, u].concat()).collect()
    }

    const LONG: &[u8] = &[0, 0, 0, 1];
    const SHORT: &[u8] = &[0, 0, 1];

    #[test]
    fn short_start_codes_become_long_and_the_extras_go() {
        let mut rewriter = Rewriter::default();
        let key = stream(SHORT, &[AUD, HEAD, PARAMS, SEI, KEY, KEY, FILLER]);
        assert_eq!(
            rewriter.picture(&key),
            Some((stream(LONG, &[HEAD, PARAMS, KEY, KEY]), true))
        );
        assert_eq!(
            rewriter.picture(&stream(SHORT, &[AUD, DELTA])),
            Some((stream(LONG, &[DELTA]), false))
        );
    }

    #[test]
    fn a_keyframe_gets_the_headers_the_encoder_gave_apart() {
        let mut rewriter = Rewriter::default();
        assert_eq!(rewriter.picture(&stream(LONG, &[KEY])), None, "no headers");
        rewriter.headers(&stream(LONG, &[HEAD, PARAMS]));
        let whole = stream(LONG, &[HEAD, PARAMS, KEY]);
        assert_eq!(rewriter.picture(&stream(LONG, &[KEY])), Some((whole, true)));
        // Newer ones in the stream replace them.
        let other: &[u8] = &[0x67, 77, 0, 31];
        let newer = stream(LONG, &[other, PARAMS, KEY]);
        assert_eq!(rewriter.picture(&newer), Some((newer.clone(), true)));
        let after = rewriter.picture(&stream(SHORT, &[KEY]));
        assert_eq!(after, Some((newer, true)));
    }

    #[test]
    fn what_holds_no_picture_gives_none() {
        let mut rewriter = Rewriter::default();
        for data in [
            &[][..],
            &[0, 0, 1],
            &[0, 0, 0, 1],
            &[1, 2, 3],
            &stream(LONG, &[AUD, SEI]),
        ] {
            assert_eq!(rewriter.picture(data), None, "{data:?}");
        }
        // Zeros after a unit are not part of it.
        let padded = [&stream(LONG, &[DELTA])[..], &[0; 9]].concat();
        let clean = Some((stream(LONG, &[DELTA]), false));
        assert_eq!(rewriter.picture(&padded), clean);
    }
}
