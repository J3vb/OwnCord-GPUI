//! H.264 from the graphics card's own encoder, through Media Foundation.
//!
//! The encoder works by itself and says on a thread of Media Foundation when
//! it can take a picture and when one is finished. Pictures stay on the card
//! until they are video.

use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_NOTIMPL, S_OK};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonBufferSize, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncCommonRateControlMode, CODECAPI_AVEncMPVDefaultBPictureCount,
    CODECAPI_AVEncMPVGOPSize, CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode,
    ICodecAPI, IMF2DBuffer, IMFActivate, IMFAsyncCallback, IMFAsyncCallback_Impl, IMFAsyncResult,
    IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaEventGenerator, IMFMediaType, IMFSample,
    IMFShutdown, IMFTransform, METransformHaveOutput, METransformNeedInput, MF_E_NOTACCEPTING,
    MF_E_TOPO_CODEC_NOT_FOUND, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
    MF_LOW_LATENCY, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_MPEG2_LEVEL, MF_MT_MPEG2_PROFILE,
    MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE,
    MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX, MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC,
    MF_TRANSFORM_ASYNC_UNLOCK, MFMediaType_Video, MFNominalRange_16_235,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_ADAPTER_LUID, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_HARDWARE_VENDOR_ID_Attribute,
    MFT_FRIENDLY_NAME_Attribute, MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_MESSAGE_SET_D3D_MANAGER, MFT_MESSAGE_TYPE, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO, MFVideoFormat_H264,
    MFVideoFormat_NV12, MFVideoInterlace_Progressive, MFVideoPrimaries_BT709, MFVideoTransFunc_709,
    MFVideoTransferMatrix_BT709, eAVEncCommonRateControlMode_CBR, eAVEncH264VProfile_High,
    eAVEncH264VProfile_Main,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{Error, GUID, Interface, Ref, Result, implement};

use windows_core::IUnknownImpl;

use super::gpu::{Gpu, Picture};
use crate::media_foundation::{Functions, buffer, bytes, media_type, sample, taken, text};
use crate::screen::annexb::Rewriter;
use crate::screen::rules::level;
use crate::screen::{Encoded, Link, Size, lock};

/// The most pictures the encoder holds. More would only add delay.
pub(super) const UNDER_WAY: usize = 4;
/// An encoder that does nothing for this long hangs.
const STUCK: Duration = Duration::from_secs(2);
/// Pictures between two keyframes nobody asked for.
const KEYFRAMES_APART: u32 = 3000;

/// What the encoder said and nobody acted on yet.
#[derive(Debug, Default)]
struct Told {
    wants: usize,
    finished: usize,
    broken: Option<Error>,
}

/// Takes the encoder's events, on a thread of Media Foundation.
#[implement(IMFAsyncCallback)]
struct Listener {
    /// The two hold each other until the encoder is shut down, which ends the
    /// events.
    events: IMFMediaEventGenerator,
    told: Arc<Mutex<Told>>,
    link: Arc<Link>,
}

impl IMFAsyncCallback_Impl for Listener_Impl {
    fn GetParameters(&self, _: *mut u32, _: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Invoke(&self, result: Ref<IMFAsyncResult>) -> Result<()> {
        let kind = self.kind(result);
        {
            let mut told = lock(&self.told);
            match &kind {
                Ok(kind) if *kind == METransformNeedInput.0 => told.wants += 1,
                Ok(kind) if *kind == METransformHaveOutput.0 => told.finished += 1,
                Ok(_) => {}
                Err(e) => told.broken = Some(e.clone()),
            }
        }
        if kind.is_ok() {
            let next: IMFAsyncCallback = self.to_interface();
            // SAFETY: live interfaces; the generator keeps its own reference.
            let asked = unsafe { self.events.BeginGetEvent(&next, None) };
            if let Err(e) = asked {
                lock(&self.told).broken = Some(e);
            }
        }
        self.link.bell.ring();
        Ok(())
    }
}

impl Listener {
    fn kind(&self, result: Ref<IMFAsyncResult>) -> Result<i32> {
        // SAFETY: the result Media Foundation gave for this generator.
        let event = unsafe { self.events.EndGetEvent(result.ok()?) }?;
        // SAFETY: a plain question to a live event.
        unsafe { event.GetStatus() }?.ok()?;
        // SAFETY: as above.
        let kind = unsafe { event.GetType() }?;
        Ok(kind.cast_signed())
    }
}

/// What is encoded.
#[derive(Clone)]
pub(super) enum Input {
    /// A picture on the card.
    Picture(Rc<Picture>),
    /// NV12 in memory, for the software encoder the tests use.
    #[cfg(test)]
    Memory(Rc<Vec<u8>>),
}

impl Input {
    fn buffer(&self) -> Result<IMFMediaBuffer> {
        match self {
            Self::Picture(picture) => surface(&picture.texture),
            #[cfg(test)]
            Self::Memory(data) => buffer(data.len(), 0, data),
        }
    }
}

fn surface(texture: &ID3D11Texture2D) -> Result<IMFMediaBuffer> {
    let functions = Functions::get().ok_or_else(Error::empty)?;
    let mut made = None;
    // SAFETY: the id and the texture belong together, and `made` is valid for
    // the call, which stores an owned interface.
    unsafe {
        (functions.create_surface_buffer)(
            &ID3D11Texture2D::IID,
            texture.as_raw(),
            0,
            false.into(),
            &raw mut made,
        )
    }
    .ok()?;
    let buffer = made.ok_or_else(Error::empty)?;
    let plane: IMF2DBuffer = buffer.cast()?;
    // SAFETY: a plain question to a live buffer.
    let length = unsafe { plane.GetContiguousLength() }?;
    // SAFETY: the length the buffer itself gave.
    unsafe { buffer.SetCurrentLength(length) }?;
    Ok(buffer)
}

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
    made: Instant,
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

/// `VEN_10DE` as the number the card gives.
pub(super) fn vendor_id(text: &str) -> Option<u32> {
    let digits = text.trim().to_ascii_uppercase();
    u32::from_str_radix(digits.strip_prefix("VEN_")?, 16).ok()
}

/// The H.264 encoders of graphics cards, the best first, and whether each is
/// surely of the card of `gpu`.
fn hardware(gpu: &Gpu) -> Result<Vec<(IMFActivate, bool)>> {
    let own = own_hardware(gpu).unwrap_or_else(|error| {
        tracing::info!(target: "owncord_platform", %error, "no encoders by graphics card");
        Vec::new()
    });
    let sure = !own.is_empty();
    let found = if sure { own } else { any_hardware()? };
    Ok(found.into_iter().map(|e| (e, sure)).collect())
}

static WANTED: MFT_REGISTER_TYPE_INFO = MFT_REGISTER_TYPE_INFO {
    guidMajorType: MFMediaType_Video,
    guidSubtype: MFVideoFormat_H264,
};

fn best_first() -> u32 {
    (MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER)
        .0
        .cast_unsigned()
}

/// The encoders of this card.
fn own_hardware(gpu: &Gpu) -> Result<Vec<IMFActivate>> {
    let functions = Functions::get().ok_or_else(Error::empty)?;
    let enumerate = functions.enum_transforms_of.ok_or(E_NOTIMPL)?;
    let mut card = None;
    // SAFETY: `card` is valid for the call, which stores an owned interface.
    unsafe { (functions.create_attributes)(&raw mut card, 1) }.ok()?;
    let card = card.ok_or_else(Error::empty)?;
    // The structure as it lies in memory.
    let [a, b, c, d] = gpu.luid.LowPart.to_ne_bytes();
    let [e, f, g, h] = gpu.luid.HighPart.to_ne_bytes();
    // SAFETY: the id and the bytes live through the call.
    unsafe { card.SetBlob(&MFT_ENUM_ADAPTER_LUID, &[a, b, c, d, e, f, g, h]) }?;
    let mut found = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: the pointers are valid for the call, which stores an array of
    // `count` owned interfaces that the caller frees.
    unsafe {
        enumerate(
            MFT_CATEGORY_VIDEO_ENCODER,
            best_first(),
            std::ptr::null(),
            &raw const WANTED,
            card.as_raw(),
            &raw mut found,
            &raw mut count,
        )
    }
    .ok()?;
    // SAFETY: made by the successful call above, for the caller to free.
    Ok(unsafe { taken(found, count) })
}

/// The encoders Windows names without a card.
fn any_hardware() -> Result<Vec<IMFActivate>> {
    let functions = Functions::get().ok_or_else(Error::empty)?;
    let mut found = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: the pointers are valid for the call, which stores an array of
    // `count` owned interfaces that the caller frees.
    unsafe {
        (functions.enum_transforms)(
            MFT_CATEGORY_VIDEO_ENCODER,
            best_first(),
            std::ptr::null(),
            &raw const WANTED,
            &raw mut found,
            &raw mut count,
        )
    }
    .ok()?;
    // SAFETY: made by the successful call above, for the caller to free.
    Ok(unsafe { taken(found, count) })
}

/// Lets the encoder work with the device the pictures are on.
fn share_device(gpu: &Gpu, transform: &IMFTransform) -> Result<IMFDXGIDeviceManager> {
    let functions = Functions::get().ok_or_else(Error::empty)?;
    let (mut token, mut made) = (0, None);
    // SAFETY: both pointers are valid for the call, which stores an owned
    // interface.
    unsafe { (functions.create_device_manager)(&raw mut token, &raw mut made) }.ok()?;
    let manager: IMFDXGIDeviceManager = made.ok_or_else(Error::empty)?;
    // SAFETY: a live device, and the token that came with the manager.
    unsafe { manager.ResetDevice(&gpu.device, token) }?;
    let value = manager.as_raw().expose_provenance();
    // SAFETY: this message takes a live device manager, of which the encoder
    // keeps its own reference.
    unsafe { transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, value) }?;
    Ok(manager)
}

fn streams(transform: &IMFTransform) -> Result<(u32, u32)> {
    let (mut input, mut output) = ([0], [0]);
    // SAFETY: both arrays are valid for the call.
    match unsafe { transform.GetStreamIDs(&mut input, &mut output) } {
        // Its streams are simply numbered.
        Err(e) if e.code() == E_NOTIMPL => Ok((0, 0)),
        Err(e) if e.code() != S_OK => Err(e),
        _ => Ok((input[0], output[0])),
    }
}

fn listen(transform: &IMFTransform, link: &Arc<Link>) -> Result<Arc<Mutex<Told>>> {
    let events: IMFMediaEventGenerator = transform.cast()?;
    let told = Arc::new(Mutex::new(Told::default()));
    let listener: IMFAsyncCallback = Listener {
        events: events.clone(),
        told: Arc::clone(&told),
        link: Arc::clone(link),
    }
    .into();
    // SAFETY: live interfaces; the generator keeps its own reference.
    unsafe { events.BeginGetEvent(&listener, None) }?;
    Ok(told)
}

/// Bytes the encoder may be ahead of its bit rate: a quarter of a second.
fn room_for(bitrate: u32) -> u32 {
    bitrate / 8 / 4
}

/// Tells the encoder to give each picture at once and to keep to the bit
/// rate. An encoder may not know a setting; what comes out is H.264 anyway.
fn settings(codec: &ICodecAPI, want: Want) {
    let mut told = vec![
        tell_flag(codec, &CODECAPI_AVLowLatencyMode),
        tell(
            codec,
            &CODECAPI_AVEncCommonRateControlMode,
            eAVEncCommonRateControlMode_CBR.0.cast_unsigned(),
        ),
    ];
    told.extend(
        [
            (&CODECAPI_AVEncCommonMeanBitRate, want.bitrate),
            (&CODECAPI_AVEncCommonBufferSize, room_for(want.bitrate)),
            (&CODECAPI_AVEncMPVGOPSize, KEYFRAMES_APART),
            (&CODECAPI_AVEncMPVDefaultBPictureCount, 0),
        ]
        .map(|(key, value)| tell(codec, key, value)),
    );
    let refused = told.iter().filter(|t| t.is_err()).count();
    tracing::info!(target: "owncord_platform", refused, "encoder settings told");
}

fn tell(codec: &ICodecAPI, key: &GUID, value: u32) -> Result<()> {
    // SAFETY: the id and the value live through the call.
    unsafe { codec.SetValue(key, &VARIANT::from(value)) }
}

fn tell_flag(codec: &ICodecAPI, key: &GUID) -> Result<()> {
    // SAFETY: as in `tell`.
    unsafe { codec.SetValue(key, &VARIANT::from(true)) }
}

fn set(media: &IMFMediaType, key: &GUID, value: u32) -> Result<()> {
    // SAFETY: the id lives through the call.
    unsafe { media.SetUINT32(key, value) }
}

/// What both sides of the encoder say about the pictures.
fn kind(want: Want, subtype: GUID) -> Result<IMFMediaType> {
    let media = media_type()?;
    for (key, value) in [
        (&MF_MT_MAJOR_TYPE, &MFMediaType_Video),
        (&MF_MT_SUBTYPE, &subtype),
    ] {
        // SAFETY: both ids live through the call.
        unsafe { media.SetGUID(key, value) }?;
    }
    let both = |high: u32, low: u32| (u64::from(high) << 32) | u64::from(low);
    for (key, value) in [
        (&MF_MT_FRAME_SIZE, both(want.size.width, want.size.height)),
        (&MF_MT_FRAME_RATE, both(want.fps.max(1), 1)),
        (&MF_MT_PIXEL_ASPECT_RATIO, both(1, 1)),
    ] {
        // SAFETY: the id lives through the call.
        unsafe { media.SetUINT64(key, value) }?;
    }
    for (key, value) in [
        (&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0),
        (&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0),
        (&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0),
        (&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0),
        (&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0),
    ] {
        set(&media, key, value.cast_unsigned())?;
    }
    Ok(media)
}
