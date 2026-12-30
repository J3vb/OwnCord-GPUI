//! Rust libraries only: symphonia opens the file and decodes the sound, one
//! library per picture format.

use std::fs::File;

use anyhow::{Context, Result, anyhow, bail};
use rust_h264::decoder::Frame;
use rust_h264::nal::{parse_annex_b, parse_avcc, parse_avcc_config};
use rust_h264::threading::ThreadedDecoder;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::video::well_known::{
    CODEC_ID_AV1, CODEC_ID_H264, CODEC_ID_VP8, CODEC_ID_VP9,
};
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;

use crate::Report;

pub fn run(file: &str, threads: usize, other_h264: bool, report: &mut Report) -> Result<()> {
    let mut head = [0; 8];
    std::io::Read::read_exact(&mut File::open(file)?, &mut head)?;
    if &head[4..] == b"ftyp" {
        return mp4(file, threads, other_h264, report);
    }
    let stream = MediaSourceStream::new(Box::new(File::open(file)?), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(&Hint::new(), stream, Default::default(), Default::default())
        .context("container")?;
    let track = format
        .first_track(TrackType::Video)
        .ok_or(anyhow!("no picture track"))?;
    let id = track.id;
    let Some(CodecParameters::Video(video)) = track.codec_params.clone() else {
        bail!("no picture format")
    };
    report.width = video.width.unwrap_or_default().into();
    report.height = video.height.unwrap_or_default().into();
    let length = |base: Option<_>, duration: Option<symphonia::core::units::Duration>| {
        let base: symphonia::core::units::TimeBase = base?;
        Some(duration?.get() as f64 * f64::from(base.numer.get()) / f64::from(base.denom.get()))
    };
    report.seconds = length(track.time_base, track.duration)
        .or_else(|| length(format.media_info().time_base, format.media_info().duration))
        .unwrap_or_default();

    let mut sound = None;
    if let Some(track) = format.first_track(TrackType::Audio)
        && let Some(CodecParameters::Audio(audio)) = &track.codec_params
    {
        if audio.codec == CODEC_ID_OPUS {
            report.sound = "opus".into();
        } else {
            match symphonia::default::get_codecs()
                .make_audio_decoder(audio, &AudioDecoderOptions::default())
            {
                Ok(decoder) => sound = Some((track.id, decoder)),
                Err(error) => report.sound = format!("({error})"),
            }
        }
    }

    let extra = video
        .extra_data
        .first()
        .map(|extra| &*extra.data)
        .unwrap_or_default();
    report.codec = match video.codec {
        CODEC_ID_H264 => "h264",
        CODEC_ID_VP8 => "vp8",
        CODEC_ID_VP9 => "vp9",
        CODEC_ID_AV1 => "av1",
        _ => bail!("picture format {}", video.codec),
    }
    .into();
    let mut pictures = decoder(&report.codec, extra, threads, other_h264)?;
    report.opened();
    let mut samples = 0;
    while let Some(packet) = format.next_packet().context("container")? {
        if packet.track_id == id {
            pictures.packet(&packet.data, report)?;
        } else if let Some((track, decoder)) = &mut sound
            && *track == packet.track_id
        {
            samples += decoder.decode(&packet).context("sound")?.frames();
        }
    }
    pictures.end(report)?;
    if samples > 0 {
        report.sound = format!("{samples}");
    }
    Ok(())
}

/// An MP4 or MOV file: `re_mp4` knows the picture formats, the order the
/// pictures are shown in and the turn of the camera, symphonia does not.
fn mp4(file: &str, threads: usize, other_h264: bool, report: &mut Report) -> Result<()> {
    let (mp4, bytes) = re_mp4::Mp4::read_file(file).context("container")?;
    let track = mp4
        .tracks()
        .values()
        .find(|track| track.kind == Some(re_mp4::TrackKind::Video))
        .ok_or(anyhow!("no picture track"))?;
    (report.width, report.height) = (track.width.into(), track.height.into());
    report.seconds = track.duration as f64 / track.timescale.max(1) as f64;
    let name = track.codec_string(&mp4).unwrap_or_default();
    report.codec = match name.get(..4) {
        Some("avc1") => "h264",
        Some("vp08") => "vp8",
        Some("vp09") => "vp9",
        Some("av01") => "av1",
        _ => bail!("picture format {name}"),
    }
    .into();
    let config = track.raw_codec_config(&mp4).unwrap_or_default();
    let mut pictures = decoder(&report.codec, &config, threads, other_h264)?;
    report.opened();
    for sample in &track.samples {
        let at = usize::try_from(sample.offset)?;
        let end = at.saturating_add(usize::try_from(sample.size)?);
        pictures.packet(bytes.get(at..end).ok_or(anyhow!("cut off"))?, report)?;
    }
    pictures.end(report)
}

fn decoder(
    codec: &str,
    config: &[u8],
    threads: usize,
    other_h264: bool,
) -> Result<Box<dyn Pictures>> {
    Ok(match codec {
        "h264" if other_h264 => Box::new(Rusty::new(config)?),
        "h264" => Box::new(H264::new(config, threads)?),
        "vp8" => Box::new(vp8_decoder::Decoder::new()),
        "vp9" => Box::new(rusty_vp9::Vp9Decoder::new()),
        _ => {
            let mut settings = rav1d_safe::Settings::default();
            settings.threads = threads as u32;
            Box::new(rav1d_safe::Decoder::with_settings(settings).map_err(|e| anyhow!("{e:?}"))?)
        }
    })
}

trait Pictures {
    fn packet(&mut self, data: &[u8], report: &mut Report) -> Result<()>;
    fn end(&mut self, _report: &mut Report) -> Result<()> {
        Ok(())
    }
}

struct H264 {
    decoder: ThreadedDecoder,
    length_size: usize,
}

impl H264 {
    fn new(extra: &[u8], threads: usize) -> Result<Self> {
        let config = parse_avcc_config(extra).map_err(|error| anyhow!(error))?;
        let mut decoder = ThreadedDecoder::new(threads);
        for nal in config.sps_nals.iter().chain(&config.pps_nals) {
            decoder.decode_nal(nal).map_err(|e| anyhow!("{e:?}"))?;
        }
        Ok(Self {
            decoder,
            length_size: config.length_size,
        })
    }
}

fn h264_out(frames: Vec<Frame>, report: &mut Report) {
    for frame in frames {
        (report.width, report.height) = (frame.width, frame.height);
        report.picture(|| vec![&frame.y, &frame.u, &frame.v]);
    }
}

impl Pictures for H264 {
    fn packet(&mut self, data: &[u8], report: &mut Report) -> Result<()> {
        for nal in &parse_avcc(data, self.length_size) {
            h264_out(
                self.decoder.decode_nal(nal).map_err(|e| anyhow!("{e:?}"))?,
                report,
            );
        }
        Ok(())
    }

    fn end(&mut self, report: &mut Report) -> Result<()> {
        h264_out(self.decoder.flush(), report);
        Ok(())
    }
}

/// `rusty_h264-decoder` takes the pieces with start codes between them and
/// hands pictures back in the order they were decoded.
struct Rusty {
    decoder: rusty_h264_decoder::Decoder,
    head: Vec<u8>,
    length_size: usize,
}

impl Rusty {
    fn new(extra: &[u8]) -> Result<Self> {
        let config = parse_avcc_config(extra).map_err(|error| anyhow!(error))?;
        let mut head = Vec::new();
        let mut at = 6;
        for sets in 0..2 {
            let count = if sets == 0 {
                extra[5] & 31
            } else {
                extra[at - 1]
            };
            for _ in 0..count {
                let size = usize::from(u16::from_be_bytes([extra[at], extra[at + 1]]));
                head.extend([0, 0, 0, 1]);
                head.extend(&extra[at + 2..at + 2 + size]);
                at += 2 + size;
            }
            at += 1;
        }
        anyhow::ensure!(!parse_annex_b(&head).is_empty(), "no parameter sets");
        Ok(Self {
            decoder: rusty_h264_decoder::Decoder::new(),
            head,
            length_size: config.length_size,
        })
    }
}

impl Pictures for Rusty {
    fn packet(&mut self, data: &[u8], report: &mut Report) -> Result<()> {
        let mut unit = std::mem::take(&mut self.head);
        let mut at = 0;
        while at + self.length_size <= data.len() {
            let size = data[at..at + self.length_size]
                .iter()
                .fold(0, |all, byte| (all << 8) | usize::from(*byte));
            at += self.length_size;
            unit.extend([0, 0, 0, 1]);
            unit.extend(data.get(at..at + size).ok_or(anyhow!("cut off"))?);
            at += size;
        }
        if let Some(frame) = self.decoder.decode(&unit).map_err(|e| anyhow!("{e:?}"))? {
            report.picture(|| vec![&frame.y, &frame.u, &frame.v]);
            self.decoder.recycle_frame(frame);
        }
        Ok(())
    }
}

impl Pictures for vp8_decoder::Decoder {
    fn packet(&mut self, data: &[u8], report: &mut Report) -> Result<()> {
        if let Some(picture) = self.decode(data).map_err(|e| anyhow!("{e:?}"))? {
            let all = picture.to_i420();
            report.picture(|| vec![&all]);
        }
        Ok(())
    }
}

impl Pictures for rusty_vp9::Vp9Decoder {
    fn packet(&mut self, data: &[u8], report: &mut Report) -> Result<()> {
        self.push(data, None).map_err(|e| anyhow!("{e:?}"))?;
        loop {
            match self.next_frame() {
                Ok(frame) => report.picture(|| frame.planes.iter().map(|p| &p[..]).collect()),
                Err(rusty_vp9::Error::Again) => return Ok(()),
                Err(error) => bail!("{error:?}"),
            }
        }
    }
}

fn av1_out(frame: &rav1d_safe::Frame, report: &mut Report) {
    report.picture(|| match frame.planes() {
        rav1d_safe::Planes::Depth8(planes) => {
            let chroma = [planes.u(), planes.v()];
            let mut all = vec![];
            for plane in std::iter::once(planes.y()).chain(chroma.into_iter().flatten()) {
                for y in 0..plane.height() {
                    all.extend(&plane.row(y)[..plane.width()]);
                }
            }
            vec![&*all.leak()]
        }
        rav1d_safe::Planes::Depth16(_) => vec![],
    });
}

impl Pictures for rav1d_safe::Decoder {
    fn packet(&mut self, data: &[u8], report: &mut Report) -> Result<()> {
        let mut next = self.decode(data).map_err(|e| anyhow!("{e:?}"))?;
        while let Some(frame) = next {
            av1_out(&frame, report);
            next = self.get_frame().map_err(|e| anyhow!("{e:?}"))?;
        }
        Ok(())
    }

    fn end(&mut self, report: &mut Report) -> Result<()> {
        for frame in &self.flush().map_err(|e| anyhow!("{e:?}"))? {
            av1_out(frame, report);
        }
        Ok(())
    }
}
