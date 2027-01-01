//! The pictures and the sound of a WebM or Matroska file (RFC 9559).
//! symphonia reads the packets, from a cluster on; which cluster that is
//! comes from the file's own index, or from the clusters themselves in a file
//! that has none, as one a browser recorded.

mod packets;

use std::sync::{Arc, OnceLock};

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioCodecParameters;
use symphonia::core::codecs::video::well_known as video;
use symphonia::core::formats::probe::{Hint, Probe};
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::default::formats::MkvReader;

pub(super) use self::packets::Packets;
use super::file::{Joined, VideoFile};
use super::{Codec, Colors, Shape, VideoError};
use crate::clips::webm::{CLUSTER, EBML, Element, INFO, OPEN_SEGMENT, SEGMENT, TRACKS};

const SEEK_HEAD: u32 = 0x114D_9B74;
const SEEK: u32 = 0x4DBB;
const SEEK_ID: u32 = 0x53AB;
const SEEK_POSITION: u32 = 0x53AC;
const CUES: u32 = 0x1C53_BB6B;
const CUE_POINT: u32 = 0xBB;
const CUE_TIME: u32 = 0xB3;
const CUE_PLACES: u32 = 0xB7;
const CUE_CLUSTER: u32 = 0xF1;
const TIMESTAMP_SCALE: u32 = 0x002A_D7B1;
const DURATION: u32 = 0x4489;
const TIMESTAMP: u32 = 0xE7;
const VOID: u32 = 0xEC;
const CHECKSUM: u32 = 0xBF;

/// The most bytes read of an element that is kept whole.
const MAX_ELEMENT: u64 = 8 * 1024 * 1024;

/// The most clusters a file may have.
const MAX_CLUSTERS: usize = 200_000;

/// The most bytes the head of an element takes.
const HEAD: u64 = 12;

/// A cluster: when it starts, in nanoseconds, and where it is.
#[derive(Debug, Clone, Copy)]
struct Cluster {
    time: i64,
    at: u64,
}

/// A WebM whose tracks are read.
#[derive(Debug)]
pub(super) struct Webm {
    file: Arc<VideoFile>,
    /// The file up to its first cluster, with only what a reader needs.
    head: Vec<u8>,
    /// Nanoseconds a tick of the file is long.
    tick: u64,
    first: u64,
    end: u64,
    /// The file's index.
    cues: Vec<Cluster>,
    /// All clusters, once they were looked for.
    clusters: OnceLock<Vec<Cluster>>,
    length: Option<i64>,
    codec: Codec,
    shape: Shape,
    sound: Option<AudioCodecParameters>,
}

/// An element of the file, by where it is in it.
struct Place {
    id: u32,
    at: u64,
    data: u64,
    end: Option<u64>,
}

impl Place {
    fn of(file: &VideoFile, at: u64) -> Result<Option<Self>, VideoError> {
        let left = file.len().saturating_sub(at);
        let head = file.read(at, left.min(HEAD))?;
        Ok(Element::at(&head, 0).map(|e| Self {
            id: e.id,
            at,
            data: at + e.data as u64,
            end: e.end.map(|end| at.saturating_add(end as u64)),
        }))
    }

    /// The whole element with its head, when `whole`, or what it holds.
    fn read(&self, file: &VideoFile, whole: bool) -> Result<Vec<u8>, VideoError> {
        let from = if whole { self.at } else { self.data };
        let len = self.end.ok_or(VideoError::Unsupported)?.max(from) - from;
        if len > MAX_ELEMENT {
            return Err(VideoError::Unsupported);
        }
        file.read(from, len)
    }
}

/// The elements in `body`, with what they hold.
fn elements(body: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let element = Element::at(body, at)?;
        let end = element.end?;
        at = end;
        Some((element.id, body.get(element.data..end)?))
    })
}

fn number(body: &[u8]) -> u64 {
    (body.iter().take(8)).fold(0, |n, b| n << 8 | u64::from(*b))
}

fn child(body: &[u8], id: u32) -> Option<u64> {
    let found = elements(body).find(|(own, _)| *own == id);
    found.map(|(_, body)| number(body))
}

impl Webm {
    pub(super) fn open(file: Arc<VideoFile>) -> Result<Self, VideoError> {
        let header = Place::of(&file, 0)?.ok_or(VideoError::Unsupported)?;
        let after = header.end.ok_or(VideoError::Unsupported)?;
        let start = header.read(&file, true)?;
        let segment = Place::of(&file, after)?.ok_or(VideoError::Unsupported)?;
        if header.id != EBML || segment.id != SEGMENT {
            return Err(VideoError::Unsupported);
        }
        let end = segment.end.unwrap_or(u64::MAX).min(file.len());
        let (mut info, mut tracks, mut cues, mut first) = (None, None, None, None);
        let mut listed = None;
        let mut at = segment.data;
        while at < end {
            let Some(place) = Place::of(&file, at)? else {
                break;
            };
            match place.id {
                SEEK_HEAD if listed.is_none() => {
                    let list = place.read(&file, false)?;
                    listed = seek_cues(&list).and_then(|at| segment.data.checked_add(at));
                }
                INFO if info.is_none() => info = Some(place.read(&file, true)?),
                TRACKS if tracks.is_none() => tracks = Some(place.read(&file, true)?),
                CUES if cues.is_none() => cues = Some(place.read(&file, false)?),
                CLUSTER if first.is_none() => first = Some(place.at),
                _ => {}
            }
            if first.is_some() && info.is_some() && tracks.is_some() {
                break;
            }
            at = place.end.ok_or(VideoError::Unsupported)?;
        }
        let (Some(info), Some(tracks), Some(first)) = (info, tracks, first) else {
            return Err(VideoError::Unsupported);
        };
        let about = elements(&info).next().ok_or(VideoError::Corrupt)?.1;
        let tick = child(about, TIMESTAMP_SCALE).unwrap_or(1_000_000).max(1);
        let length = elements(about).find(|(id, _)| *id == DURATION);
        let length = length.and_then(|(_, body)| float(body)).map(|ticks| {
            // A float outside of what fits becomes the nearest that does.
            (ticks * tick as f64) as i64
        });
        // An index that cannot be read is one the file does not have.
        if cues.is_none()
            && let Some(at) = listed.filter(|at| (first..end).contains(at))
            && let Ok(Some(place)) = Place::of(&file, at)
            && place.id == CUES
        {
            cues = place.read(&file, false).ok();
        }
        let cues = cues.map(|body| points(&body, segment.data, (first, end), tick));
        let head = [&start, OPEN_SEGMENT.as_slice(), &info, &tracks].concat();
        let mut webm = Self {
            file,
            head,
            tick,
            first,
            end,
            cues: cues.unwrap_or_default(),
            clusters: OnceLock::new(),
            length: length.filter(|l| *l > 0),
            codec: Codec::Vp8,
            shape: Shape::new(0, 0, None),
            sound: None,
        };
        webm.tracks()?;
        Ok(webm)
    }

    /// Reads what the first track of pictures and the first of sound hold.
    fn tracks(&mut self) -> Result<(), VideoError> {
        let format = self.reader(self.first)?;
        let track = format.first_track(TrackType::Video);
        let Some(CodecParameters::Video(pictures)) =
            track.and_then(|track| track.codec_params.as_ref())
        else {
            return Err(VideoError::Unsupported);
        };
        let setup = pictures.extra_data.first().map(|extra| &*extra.data);
        self.codec = match pictures.codec {
            video::CODEC_ID_H264 => Codec::H264(setup.ok_or(VideoError::Corrupt)?.into()),
            video::CODEC_ID_HEVC => Codec::H265(setup.ok_or(VideoError::Corrupt)?.into()),
            video::CODEC_ID_VP8 => Codec::Vp8,
            video::CODEC_ID_VP9 => Codec::Vp9,
            video::CODEC_ID_AV1 => Codec::Av1,
            _ => return Err(VideoError::Unsupported),
        };
        let size = |side: Option<u16>| side.unwrap_or(0).into();
        self.shape = Shape::new(size(pictures.width), size(pictures.height), None::<Colors>);
        if let Some(track) = format.first_track(TrackType::Audio)
            && let Some(CodecParameters::Audio(sound)) = &track.codec_params
        {
            self.sound = Some(sound.clone());
        }
        Ok(())
    }

    fn reader(&self, at: u64) -> Result<Box<dyn FormatReader>, VideoError> {
        let source = Joined::new(self.head.clone(), Arc::clone(&self.file), at);
        let mut probe = Probe::default();
        probe.register_format::<MkvReader<'_>>();
        probe
            .probe(
                &Hint::new(),
                MediaSourceStream::new(Box::new(source), MediaSourceStreamOptions::default()),
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|_| self.file.end().unwrap_or(VideoError::Corrupt))
    }

    pub(super) fn codec(&self) -> Codec {
        self.codec.clone()
    }

    pub(super) fn shape(&self) -> Shape {
        self.shape
    }

    pub(super) fn sound(&self) -> Option<&AudioCodecParameters> {
        self.sound.as_ref()
    }

    /// How long it plays, in nanoseconds; `None` when the file does not say.
    pub(super) fn stated_length(&self) -> Option<i64> {
        self.length
    }

    /// The last time at or before `time` where the index lets decoding start.
    /// With `look` a file without one is gone over for its clusters.
    pub(super) fn start_near(&self, time: i64, look: bool) -> Option<i64> {
        let list = match self.cues.as_slice() {
            [] if look => self.all(),
            cues => cues,
        };
        let later = list.partition_point(|c| c.time <= time);
        list.get(later.checked_sub(1)?).map(|c| c.time)
    }

    /// How long it plays, when need be from its last cluster.
    pub(super) fn length(&self) -> Result<i64, VideoError> {
        if let Some(length) = self.length {
            return Ok(length);
        }
        let mark = CLUSTER.to_be_bytes();
        let last = self.file.find_last(mark, self.first, |at| {
            let cluster = Place::of(&self.file, at)?;
            let Some(cluster) = cluster.filter(|cluster| cluster.data < self.end) else {
                return Ok(None);
            };
            let mut first = Place::of(&self.file, cluster.data)?;
            // Only these may stand in front of the time.
            for _ in 0..2 {
                let skipped = (first.as_ref()).filter(|p| matches!(p.id, CHECKSUM | VOID));
                let Some(end) = skipped.and_then(|p| p.end) else {
                    break;
                };
                first = Place::of(&self.file, end)?;
            }
            Ok(first
                .is_some_and(|first| first.id == TIMESTAMP)
                .then_some(at))
        })?;
        let mut packets = self.packets(last.unwrap_or(self.first), TrackType::Video)?;
        // The last cluster may have only sound.
        packets.track = None;
        let mut end = 0;
        while let Some(unit) = packets.read()? {
            end = end.max(unit.time.saturating_add(unit.lasts));
        }
        Ok(end)
    }

    /// Every cluster, by going over the file once.
    fn all(&self) -> &[Cluster] {
        self.clusters.get_or_init(|| {
            let mut all = Vec::new();
            // What cannot be read ends the list there.
            let _: Result<(), VideoError> = self.walk(&mut all);
            all
        })
    }

    fn walk(&self, all: &mut Vec<Cluster>) -> Result<(), VideoError> {
        let mut at = self.first;
        let mut open = None;
        while at < self.end && all.len() < MAX_CLUSTERS {
            let Some(place) = Place::of(&self.file, at)? else {
                return Ok(());
            };
            at = match (place.id, place.end) {
                (CLUSTER, _) => {
                    open = Some(place.at);
                    place.data
                }
                (TIMESTAMP, Some(end)) => {
                    let ticks = number(&place.read(&self.file, false)?);
                    if let Some(at) = open.take() {
                        let time = self.nanos(ticks);
                        all.push(Cluster { time, at });
                    }
                    end
                }
                (_, Some(end)) => end,
                (_, None) => return Ok(()),
            };
        }
        Ok(())
    }

    fn nanos(&self, ticks: u64) -> i64 {
        i64::try_from(ticks.saturating_mul(self.tick)).unwrap_or(i64::MAX)
    }

    fn packets(&self, at: u64, kind: TrackType) -> Result<Packets, VideoError> {
        Packets::new(self.reader(at)?, Arc::clone(&self.file), kind, &self.codec)
    }

    /// The clusters to start at to have what is at `time`, the best first.
    fn places(&self, time: i64) -> Vec<u64> {
        let near = |list: &[Cluster]| {
            let later = list.partition_point(|c| c.time <= time);
            let mut back = 1;
            let mut out = Vec::new();
            let mut ix = later;
            while ix > 0 {
                ix = ix.saturating_sub(back);
                back *= 2;
                out.extend(list.get(ix).map(|c| c.at));
            }
            out
        };
        let mut places = near(&self.cues);
        if places.is_empty() && time > 0 {
            places = near(self.all());
        }
        places.push(self.first);
        places
    }

    /// The pictures from the last place at or before `time` where decoding
    /// can start.
    pub(super) fn pictures(&self, time: i64) -> Result<Packets, VideoError> {
        let mut last = None;
        for at in self.places(time) {
            let mut packets = self.packets(at, TrackType::Video)?;
            packets.skip_to_key()?;
            let starts = packets.starts();
            let good = starts.is_some_and(|starts| starts <= time);
            last = Some(packets);
            if good {
                break;
            }
        }
        last.ok_or(VideoError::Corrupt)
    }

    /// The sound from `time` on.
    pub(super) fn sound_from(&self, time: i64) -> Result<Packets, VideoError> {
        let at = self.places(time).first().copied().unwrap_or(self.first);
        self.packets(at, TrackType::Audio)
    }
}

/// Where a list of the file's parts says its index is.
fn seek_cues(list: &[u8]) -> Option<u64> {
    let mut seeks = elements(list).filter(|(id, _)| *id == SEEK);
    let (_, cues) = seeks.find(|(_, body)| child(body, SEEK_ID) == Some(CUES.into()))?;
    child(cues, SEEK_POSITION)
}

fn points(cues: &[u8], segment: u64, (first, end): (u64, u64), tick: u64) -> Vec<Cluster> {
    let point = |body| {
        let ticks = child(body, CUE_TIME)?;
        let (_, places) = elements(body).find(|(id, _)| *id == CUE_PLACES)?;
        let at = segment.checked_add(child(places, CUE_CLUSTER)?)?;
        let time = i64::try_from(ticks.checked_mul(tick)?).ok()?;
        (first..end).contains(&at).then_some(Cluster { time, at })
    };
    let mut all: Vec<_> = elements(cues)
        .filter(|(id, _)| *id == CUE_POINT)
        .filter_map(|(_, body)| point(body))
        .take(MAX_CLUSTERS)
        .collect();
    all.sort_by_key(|c| (c.time, c.at));
    all
}

fn float(body: &[u8]) -> Option<f64> {
    let value = match body.len() {
        4 => f32::from_be_bytes(body.try_into().ok()?).into(),
        8 => f64::from_be_bytes(body.try_into().ok()?),
        _ => return None,
    };
    (value.is_finite() && value > 0.).then_some(value)
}
