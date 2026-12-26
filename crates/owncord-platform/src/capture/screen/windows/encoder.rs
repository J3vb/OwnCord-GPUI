//! H.264 from the graphics card's own encoder, through Media Foundation.
//!
//! The encoder works by itself and says on a thread of Media Foundation when
//! it can take a picture and when one is finished. Pictures stay on the card
//! until they are video.

use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonBufferSize, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncVideoForceKeyFrame, ICodecAPI, IMFActivate, IMFDXGIDeviceManager, IMFSample,
    IMFShutdown, IMFTransform, MF_E_NOTACCEPTING, MF_E_TOPO_CODEC_NOT_FOUND,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_LOW_LATENCY,
    MF_MT_AVG_BITRATE, MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_MPEG2_LEVEL, MF_MT_MPEG2_PROFILE,
    MF_MT_SUBTYPE, MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK,
    MFT_ENUM_HARDWARE_VENDOR_ID_Attribute, MFT_FRIENDLY_NAME_Attribute, MFT_MESSAGE_COMMAND_FLUSH,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_TYPE, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFVideoFormat_H264, MFVideoFormat_NV12,
    eAVEncH264VProfile_High, eAVEncH264VProfile_Main,
};
use windows::core::{Error, GUID, Interface, Result};

use super::gpu::Gpu;
use crate::media_foundation::{buffer, bytes, sample, text};
use crate::screen::annexb::Rewriter;
use crate::screen::rules::level;
use crate::screen::{Encoded, Link, Size, lock};

mod hardware;
mod input;
mod listener;
mod settings;

pub(super) use hardware::vendor_id;
use hardware::{hardware, share_device};
pub(super) use input::Input;
use listener::{Told, listen};
use settings::{kind, room_for, set, settings, streams, tell};

/// The most pictures the encoder holds. More would only add delay.
pub(super) const UNDER_WAY: usize = 4;
/// An encoder that does nothing for this long hangs.
const STUCK: Duration = Duration::from_secs(2);
/// One that cannot change its bit rate is made again for another one, which
/// costs a keyframe: not sooner than this after it was made.
pub(super) const ENCODERS_APART: Duration = Duration::from_secs(5);
/// Pictures between two keyframes nobody asked for.
const KEYFRAMES_APART: u32 = 3000;

/// A picture the encoder works on.
struct Ahead {
    /// The time it was given with, which its video comes back with.
    stamp: i64,
    /// Keeps it from being drawn over.
    _input: Input,
    given: Instant,
    at: Instant,
    repeat: bool,
}

/// What an encoder is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Want {
    pub(super) size: Size,
    pub(super) fps: u32,
    pub(super) bitrate: u32,
}

/// Shuts the encoder down, also one that was not set up completely.
struct Running {
    transform: IMFTransform,
    activation: Option<IMFActivate>,
    /// The encoder uses the device through it.
    manager: Option<IMFDXGIDeviceManager>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = message(&self.transform, MFT_MESSAGE_COMMAND_FLUSH);
        let _ = message(&self.transform, MFT_MESSAGE_NOTIFY_END_STREAMING);
        if let Ok(shutdown) = self.transform.cast::<IMFShutdown>() {
            // SAFETY: a plain call; the encoder is not used after it.
            let _ = unsafe { shutdown.Shutdown() };
        }
        if let Some(activation) = &self.activation {
            // SAFETY: as above.
            let _ = unsafe { activation.ShutdownObject() };
        }
        self.manager = None;
    }
}

fn message(transform: &IMFTransform, message: MFT_MESSAGE_TYPE) -> Result<()> {
    // SAFETY: only messages without a value are sent this way.
    unsafe { transform.ProcessMessage(message, 0) }
}

/// An encoder for one size and rate of pictures.
pub(super) struct Encoder {
    running: Running,
    codec: Option<ICodecAPI>,
    /// `None` for one that does not work by itself.
    told: Option<Arc<Mutex<Told>>>,
    streams: (u32, u32),
    pub(super) want: Want,
    pub(super) name: String,
    rewriter: Rewriter,
    ahead: VecDeque<Ahead>,
    pub(super) made: Instant,
    stamp: i64,
    /// Since when it takes nothing.
    full: Option<Instant>,
}

impl Encoder {
    /// The first encoder of the card that takes this.
    pub(super) fn new(gpu: &Gpu, want: Want, link: &Arc<Link>) -> Result<Self> {
        let mut last = Error::from(MF_E_TOPO_CODEC_NOT_FOUND);
        for (activation, sure) in hardware(gpu)? {
            let name = text(&activation, MFT_FRIENDLY_NAME_Attribute).unwrap_or_default();
            let vendor = text(&activation, MFT_ENUM_HARDWARE_VENDOR_ID_Attribute);
            // Another card's encoder could not read the pictures.
            let other = vendor.as_deref().and_then(vendor_id);
            let other = !sure && other.is_some_and(|v| v != gpu.vendor);
            tracing::info!(target: "owncord_platform", name, vendor, sure, other, "encoder found");
            if other {
                last = MF_E_TOPO_CODEC_NOT_FOUND.into();
                continue;
            }
            // SAFETY: a plain call on a live interface; COM and Media
            // Foundation run on this thread.
            let made = unsafe { activation.ActivateObject::<IMFTransform>() };
            let made = made.and_then(|transform| {
                let running = Running {
                    transform,
                    activation: Some(activation),
                    manager: None,
                };
                Self::set_up(running, Some(gpu), want, name.clone(), link)
            });
            match made {
                Ok(encoder) => return Ok(encoder),
                Err(error) => {
                    tracing::info!(target: "owncord_platform", name, %error, "encoder left out");
                    last = error;
                }
            }
        }
        Err(last)
    }

    /// Windows' own encoder, without a graphics card.
    #[cfg(test)]
    pub(super) fn software(want: Want, link: &Arc<Link>) -> Result<Self> {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
        const MICROSOFT: GUID = GUID::from_u128(0x6ca5_0344_051a_4ded_9779_a433_0516_5e35);
        // SAFETY: a plain COM constructor, on a thread that runs COM.
        let transform = unsafe { CoCreateInstance(&MICROSOFT, None, CLSCTX_INPROC_SERVER) }?;
        let running = Running {
            transform,
            activation: None,
            manager: None,
        };
        Self::set_up(running, None, want, "software".into(), link)
    }

    fn set_up(
        mut running: Running,
        gpu: Option<&Gpu>,
        want: Want,
        name: String,
        link: &Arc<Link>,
    ) -> Result<Self> {
        let transform = running.transform.clone();
        // SAFETY: a plain call on a live interface.
        let attributes = unsafe { transform.GetAttributes() }?;
        // SAFETY: the id lives through the call.
        let flag = |key: &GUID| unsafe { attributes.GetUINT32(key) }.is_ok_and(|v| v != 0);
        let alone = flag(&MF_TRANSFORM_ASYNC);
        if alone {
            // SAFETY: the id lives through the call.
            unsafe { attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1) }?;
        }
        // SAFETY: as above.
        let _ = unsafe { attributes.SetUINT32(&MF_LOW_LATENCY, 1) };
        if let Some(gpu) = gpu {
            if !flag(&MF_SA_D3D11_AWARE) {
                return Err(E_NOTIMPL.into());
            }
            running.manager = Some(share_device(gpu, &transform)?);
        }
        let codec = transform.cast::<ICodecAPI>().ok();
        if let Some(codec) = &codec {
            settings(codec, want);
        }
        let streams = streams(&transform)?;
        let mut accepted = Err(Error::empty());
        let high = eAVEncH264VProfile_High.0.cast_unsigned();
        let main = eAVEncH264VProfile_Main.0.cast_unsigned();
        let wanted = level(want.size, want.fps, want.bitrate);
        for (profile, level) in [(high, Some(wanted)), (high, None), (main, None)] {
            let output = kind(want, MFVideoFormat_H264)?;
            set(&output, &MF_MT_AVG_BITRATE, want.bitrate)?;
            set(&output, &MF_MT_MPEG2_PROFILE, profile)?;
            if let Some(level) = level {
                set(&output, &MF_MT_MPEG2_LEVEL, level)?;
            }
            // SAFETY: a plain call on live interfaces.
            accepted = unsafe { transform.SetOutputType(streams.1, &output, 0) };
            if accepted.is_ok() {
                break;
            }
        }
        accepted?;
        let input = kind(want, MFVideoFormat_NV12)?;
        // SAFETY: a plain call on live interfaces.
        unsafe { transform.SetInputType(streams.0, &input, 0) }?;
        let told = alone.then(|| listen(&transform, link)).transpose()?;
        message(&transform, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING)?;
        message(&transform, MFT_MESSAGE_NOTIFY_START_OF_STREAM)?;
        let mut encoder = Self {
            running,
            codec,
            told,
            streams,
            want,
            name,
            rewriter: Rewriter::default(),
            ahead: VecDeque::new(),
            made: Instant::now(),
            stamp: -1,
            full: None,
        };
        encoder.headers();
        Ok(encoder)
    }

    /// Takes the headers an encoder keeps apart from its pictures.
    fn headers(&mut self) {
        // SAFETY: a plain call on a live interface.
        let current = unsafe { self.running.transform.GetOutputCurrentType(self.streams.1) };
        let Ok(current) = current else {
            return;
        };
        let key = &MF_MT_MPEG_SEQUENCE_HEADER;
        // SAFETY: the id lives through the call.
        let Ok(size) = (unsafe { current.GetBlobSize(key) }) else {
            return;
        };
        let mut data = vec![0; usize::try_from(size).unwrap_or(0)];
        // SAFETY: the buffer has the size the call before gave.
        if unsafe { current.GetBlob(key, &mut data, None) }.is_ok() {
            self.rewriter.headers(&data);
        }
    }

    /// Another bit rate from the next picture on; `false` when this encoder
    /// needs to be made again for it.
    pub(super) fn set_bitrate(&mut self, bitrate: u32) -> bool {
        let taken = self.codec.as_ref().is_some_and(|codec| {
            let _ = tell(codec, &CODECAPI_AVEncCommonBufferSize, room_for(bitrate));
            tell(codec, &CODECAPI_AVEncCommonMeanBitRate, bitrate).is_ok()
        });
        if taken {
            self.want.bitrate = bitrate;
        }
        taken
    }

    /// Whether it takes a picture now.
    pub(super) fn room(&self) -> bool {
        self.ahead.len() < UNDER_WAY && self.told.as_ref().is_none_or(|t| lock(t).wants > 0)
    }

    /// An error when it broke, or did nothing for too long.
    pub(super) fn check(&mut self, now: Instant) -> Result<()> {
        if let Some(e) = self.told.as_ref().and_then(|t| lock(t).broken.take()) {
            return Err(e);
        }
        self.full = if self.room() {
            None
        } else {
            self.full.or(Some(now))
        };
        let oldest = self.ahead.front().map(|a| a.given);
        let stuck = |since: Instant| now.saturating_duration_since(since) > STUCK;
        if self.full.is_some_and(stuck) || oldest.is_some_and(stuck) {
            tracing::warn!(
                target: "owncord_platform",
                name = self.name,
                under_way = self.ahead.len(),
                "the encoder hangs"
            );
            return Err(MF_E_NOTACCEPTING.into());
        }
        Ok(())
    }

    /// Gives it a picture; `false` when it takes none after all.
    pub(super) fn give(
        &mut self,
        input: Input,
        at: Instant,
        repeat: bool,
        key: bool,
    ) -> Result<bool> {
        if !self.room() {
            return Ok(false);
        }
        let given = Instant::now();
        let since = given.duration_since(self.made).as_nanos() / 100;
        // Each later than the one before, also when a clock stands still.
        let stamp = i64::try_from(since)
            .unwrap_or(i64::MAX)
            .max(self.stamp.saturating_add(1));
        let sample = sample(&input.buffer()?)?;
        // SAFETY: a plain call on a live sample.
        unsafe { sample.SetSampleTime(stamp) }?;
        // SAFETY: as above.
        unsafe { sample.SetSampleDuration(10_000_000 / i64::from(self.want.fps.max(1))) }?;
        if let Some(codec) = self.codec.as_ref().filter(|_| key) {
            tell(codec, &CODECAPI_AVEncVideoForceKeyFrame, 1)?;
        }
        // SAFETY: a plain call on live interfaces; the encoder keeps its own
        // reference to the sample.
        let taken = unsafe {
            self.running
                .transform
                .ProcessInput(self.streams.0, &sample, 0)
        };
        match taken {
            Err(e) if e.code() == MF_E_NOTACCEPTING => return Ok(false),
            taken => taken?,
        }
        if let Some(told) = &self.told {
            let mut told = lock(told);
            told.wants = told.wants.saturating_sub(1);
        }
        self.stamp = stamp;
        self.ahead.push_back(Ahead {
            stamp,
            _input: input,
            given,
            at,
            repeat,
        });
        Ok(true)
    }

    /// The next finished picture.
    pub(super) fn finished(&mut self) -> Result<Option<Encoded>> {
        loop {
            if let Some(told) = &self.told {
                let mut told = lock(told);
                if told.finished == 0 {
                    return Ok(None);
                }
                told.finished -= 1;
            }
            match self.output() {
                Ok(Some(sample)) => {
                    if let Some(encoded) = self.encoded(&sample)? {
                        return Ok(Some(encoded));
                    }
                }
                Ok(None) => {}
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                    if self.told.is_none() {
                        return Ok(None);
                    }
                }
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.changed()?,
                Err(e) => return Err(e),
            }
        }
    }

    fn output(&self) -> Result<Option<IMFSample>> {
        let transform = &self.running.transform;
        // SAFETY: a plain question to a live interface.
        let about = unsafe { transform.GetOutputStreamInfo(self.streams.1) }?;
        let own = MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0.cast_unsigned();
        let room = if about.dwFlags & own == 0 {
            // No picture is larger than the one it was made from.
            let raw = self.want.size.width.saturating_mul(self.want.size.height);
            let size = about.cbSize.max(raw.saturating_mul(2));
            let size = usize::try_from(size).unwrap_or(0);
            Some(sample(&buffer(size, about.cbAlignment.max(1) - 1, &[])?)?)
        } else {
            None
        };
        let mut output = [MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: self.streams.1,
            pSample: ManuallyDrop::new(room),
            ..MFT_OUTPUT_DATA_BUFFER::default()
        }];
        let mut status = 0;
        // SAFETY: the buffer and the status are valid for the call.
        let done = unsafe { transform.ProcessOutput(0, &mut output, &raw mut status) };
        let [output] = output;
        // Both are taken over whatever the call said.
        let sample = ManuallyDrop::into_inner(output.pSample);
        drop(ManuallyDrop::into_inner(output.pEvents));
        done.map(|()| sample)
    }

    fn encoded(&mut self, sample: &IMFSample) -> Result<Option<Encoded>> {
        // SAFETY: a plain question to a live sample.
        let stamp = unsafe { sample.GetSampleTime() }.unwrap_or(self.stamp);
        let Some(ahead) = self.arrived(stamp) else {
            return Ok(None);
        };
        let picture = self.rewriter.picture(&bytes(sample)?);
        Ok(picture.map(|(bytes, key)| Encoded {
            bytes,
            key,
            size: self.want.size,
            at: ahead.at,
            repeat: ahead.repeat,
            encoding: ahead.given.elapsed(),
            skipped: 0,
            captured: 0,
        }))
    }

    /// The picture that became the video of `stamp`: the nearest one, since
    /// encoders round the time. Pictures come out in order, so the ones
    /// before it were left out by the encoder.
    fn arrived(&mut self, stamp: i64) -> Option<Ahead> {
        let nearest = (0..self.ahead.len())
            .min_by_key(|n| self.ahead.get(*n).map(|a| a.stamp.abs_diff(stamp)))?;
        self.ahead.drain(..=nearest).next_back()
    }

    /// The encoder wants to give its video in another way.
    fn changed(&mut self) -> Result<()> {
        let (transform, stream) = (&self.running.transform, self.streams.1);
        // SAFETY: a plain question to a live interface.
        let offered = unsafe { transform.GetOutputAvailableType(stream, 0) }?;
        // SAFETY: the id lives through the call.
        let subtype = unsafe { offered.GetGUID(&MF_MT_SUBTYPE) }?;
        if subtype != MFVideoFormat_H264 {
            return Err(MF_E_TRANSFORM_STREAM_CHANGE.into());
        }
        // SAFETY: a plain call on live interfaces.
        unsafe { transform.SetOutputType(stream, &offered, 0) }?;
        self.headers();
        Ok(())
    }
}
