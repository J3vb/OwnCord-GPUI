//! The packets of a WebM as symphonia reads them.

use std::sync::Arc;

use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatReader, TrackType};
use symphonia::core::units::TimeBase;

use crate::videos::file::VideoFile;
use crate::videos::{Codec, REORDER, Unit, VideoError, decoder};

/// A packet, and how long it lasts when the file says so.
pub(super) struct Packet {
    pub(super) time: i64,
    pub(super) lasts: i64,
    unit: Unit,
}

/// The packets of one track, from a cluster on.
pub(in crate::videos) struct Packets {
    format: Box<dyn FormatReader>,
    file: Arc<VideoFile>,
    /// `None` for all of them.
    pub(super) track: Option<u32>,
    base: Option<TimeBase>,
    /// Of pictures: what tells where decoding can start.
    codec: Option<Codec>,
    ahead: Vec<Packet>,
    over: bool,
}

impl Packets {
    pub(super) fn new(
        format: Box<dyn FormatReader>,
        file: Arc<VideoFile>,
        kind: TrackType,
        codec: &Codec,
    ) -> Result<Self, VideoError> {
        let track = format.first_track(kind).ok_or(VideoError::Corrupt)?;
        Ok(Self {
            track: Some(track.id),
            base: track.time_base,
            codec: matches!(kind, TrackType::Video).then(|| codec.clone()),
            format,
            file,
            ahead: Vec::new(),
            over: false,
        })
    }

    /// When the packet starts that comes next, if one was read ahead.
    pub(super) fn starts(&self) -> Option<i64> {
        self.ahead.first().map(|packet| packet.time)
    }

    pub(super) fn read(&mut self) -> Result<Option<Packet>, VideoError> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(None),
                Err(error) => {
                    return match (self.file.end(), error) {
                        (Some(why), _) => Err(why),
                        // A file cut short ends at the cut.
                        (None, SymError::IoError(_)) => Ok(None),
                        (None, _) => Err(VideoError::Corrupt),
                    };
                }
            };
            if self.track.is_some_and(|track| track != packet.track_id) {
                continue;
            }
            let base = self
                .base
                .map_or((1, 1_000_000), |base| (base.numer.get(), base.denom.get()));
            let nanos = |ticks: i64| {
                let all = i128::from(ticks) * i128::from(base.0) * 1_000_000_000;
                i64::try_from(all / i128::from(base.1)).unwrap_or(i64::MAX)
            };
            let time = nanos(packet.pts.get());
            let ticks = i64::try_from(packet.dur.get()).unwrap_or(0);
            let key = (self.codec.as_ref()).is_none_or(|c| decoder::is_key(c, &packet.data));
            return Ok(Some(Packet {
                time,
                lasts: nanos(ticks),
                unit: Unit {
                    time,
                    settled: i64::MAX,
                    next: i64::MAX,
                    key,
                    trim: (packet.trim_start.get(), packet.trim_end.get()),
                    data: packet.data.into_vec(),
                },
            }));
        }
    }

    /// Goes on to the first packet decoding can start with.
    pub(super) fn skip_to_key(&mut self) -> Result<(), VideoError> {
        while let Some(packet) = self.read()? {
            if packet.unit.key {
                self.ahead.push(packet);
                return Ok(());
            }
        }
        self.over = true;
        Ok(())
    }

    pub(in crate::videos) fn next(&mut self) -> Result<Option<Unit>, VideoError> {
        // Only H.264 and H.265 show pictures in another order than they are
        // decoded: what was read ahead says that none is still to come before
        // one.
        let ahead = if matches!(self.codec, Some(Codec::H264(_) | Codec::H265(_))) {
            REORDER
        } else {
            1
        };
        while !self.over && self.ahead.len() <= ahead {
            match self.read()? {
                Some(packet) => self.ahead.push(packet),
                None => self.over = true,
            }
        }
        if self.ahead.is_empty() {
            return Ok(None);
        }
        let mut unit = self.ahead.remove(0).unit;
        unit.before(self.ahead.iter().map(|p| p.time));
        unit.settled = self.ahead.iter().map(|p| p.time).min().unwrap_or(i64::MAX);
        Ok(Some(unit))
    }
}
