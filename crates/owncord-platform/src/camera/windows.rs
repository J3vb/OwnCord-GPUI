//! Cameras over Media Foundation's source reader (D-283). The reader works
//! asynchronously: a camera that hangs keeps neither [`Reader::next`] nor
//! the drop waiting.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_ACCESSDENIED, ERROR_DEVICE_NOT_CONNECTED};
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFMediaBuffer, IMFMediaEvent, IMFMediaSource, IMFMediaType,
    IMFSample, IMFSourceReader, IMFSourceReaderCallback, IMFSourceReaderCallback_Impl,
    IMFSourceReaderEx, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_E_HW_MFT_FAILED_START_STREAMING,
    MF_E_VIDEO_DEVICE_LOCKED, MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED,
    MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_ASYNC_CALLBACK, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MF_VERSION, MFMediaType_Video,
    MFSTARTUP_LITE, MFVideoFormat_H264, MFVideoFormat_MJPG, MFVideoFormat_NV12,
};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{Error, GUID, HRESULT, Interface, PCSTR, PCWSTR, PWSTR, Ref, implement, s, w};

use super::{CameraDevice, CameraError, CameraFrame, CameraRequest, Chroma, Mode, pick_mode};

/// The one stream read.
#[expect(clippy::cast_sign_loss, reason = "the constant is a bit pattern")]
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
#[expect(clippy::cast_sign_loss, reason = "the constant is a bit pattern")]
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

/// The flags of a read, as the callback gets them.
const ERROR: u32 = MF_SOURCE_READERF_ERROR.0 as u32;
const END: u32 = MF_SOURCE_READERF_ENDOFSTREAM.0 as u32;
const CHANGED: u32 = MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32;

/// A COM error as the caller tells them apart.
#[expect(clippy::needless_pass_by_value, reason = "for `map_err`")]
fn reason(error: Error) -> CameraError {
    let code = error.code();
    #[cfg(test)]
    println!("camera error {error:?}");
    tracing::info!(target: "owncord_platform", code = format_args!("{:#010x}", code.0), "camera error");
    if code == E_ACCESSDENIED {
        CameraError::Denied
    } else if [
        MF_E_HW_MFT_FAILED_START_STREAMING,
        MF_E_VIDEO_DEVICE_LOCKED,
        MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED,
    ]
    .contains(&code)
    {
        CameraError::Busy
    } else if code == MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED
        || code == HRESULT::from_win32(ERROR_DEVICE_NOT_CONNECTED.0)
    {
        CameraError::Gone
    } else {
        CameraError::Failed
    }
}

/// The functions of Media Foundation, looked up when the first camera is.
/// The N editions of Windows come without it, and a program that names it in
/// its import table does not start there (G-649).
struct Functions {
    startup: Startup,
    shutdown: Shutdown,
    create_attributes: CreateAttributes,
    create_media_type: CreateMediaType,
    enum_device_sources: EnumDeviceSources,
    create_source_reader: CreateSourceReader,
}

type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;
type CreateAttributes = unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT;
type CreateMediaType = unsafe extern "system" fn(*mut Option<IMFMediaType>) -> HRESULT;
type EnumDeviceSources =
    unsafe extern "system" fn(*mut c_void, *mut *mut Option<IMFActivate>, *mut u32) -> HRESULT;
type CreateSourceReader =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *mut Option<IMFSourceReader>) -> HRESULT;
type Address = unsafe extern "system" fn() -> isize;

fn address(library: PCWSTR, name: PCSTR) -> windows::core::Result<Address> {
    // SAFETY: the name is a literal; a library of the system folder, which
    // stays loaded.
    let library = unsafe { LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }?;
    // SAFETY: a live library and a literal.
    unsafe { GetProcAddress(library, name) }.ok_or_else(Error::from_thread)
}

impl Functions {
    fn load() -> windows::core::Result<Self> {
        let (plat, mf, read) = (w!("mfplat.dll"), w!("mf.dll"), w!("mfreadwrite.dll"));
        let startup = address(plat, s!("MFStartup"))?;
        let shutdown = address(plat, s!("MFShutdown"))?;
        let create_attributes = address(plat, s!("MFCreateAttributes"))?;
        let create_media_type = address(plat, s!("MFCreateMediaType"))?;
        let enum_device_sources = address(mf, s!("MFEnumDeviceSources"))?;
        let create_source_reader = address(read, s!("MFCreateSourceReaderFromMediaSource"))?;
        Ok(Self {
            // SAFETY: the documented signature of the function; an owned
            // interface that comes back is an `Option` of it.
            startup: unsafe { std::mem::transmute::<Address, Startup>(startup) },
            // SAFETY: as above.
            shutdown: unsafe { std::mem::transmute::<Address, Shutdown>(shutdown) },
            // SAFETY: as above.
            create_attributes: unsafe {
                std::mem::transmute::<Address, CreateAttributes>(create_attributes)
            },
            // SAFETY: as above.
            create_media_type: unsafe {
                std::mem::transmute::<Address, CreateMediaType>(create_media_type)
            },
            // SAFETY: as above.
            enum_device_sources: unsafe {
                std::mem::transmute::<Address, EnumDeviceSources>(enum_device_sources)
            },
            // SAFETY: as above.
            create_source_reader: unsafe {
                std::mem::transmute::<Address, CreateSourceReader>(create_source_reader)
            },
        })
    }

    fn get() -> Result<&'static Self, CameraError> {
        static FUNCTIONS: OnceLock<Option<Functions>> = OnceLock::new();
        let found = FUNCTIONS.get_or_init(|| {
            Self::load()
                .inspect_err(|e| {
                    tracing::info!(target: "owncord_platform", error = %e, "no Media Foundation");
                })
                .ok()
        });
        found.as_ref().ok_or(CameraError::Unsupported)
    }
}

/// Media Foundation, started on this thread for as long as this lives.
struct Started {
    /// COM and Media Foundation are per thread and per process: this value
    /// stays on its thread.
    _thread: std::marker::PhantomData<*const ()>,
}

impl Started {
    fn new() -> Result<Self, CameraError> {
        let functions = Functions::get()?;
        // SAFETY: a plain call; undone in `Drop` when it succeeded.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(reason)?;
        // SAFETY: a plain call, after COM started; undone in `Drop`.
        if let Err(e) = unsafe { (functions.startup)(MF_VERSION, MFSTARTUP_LITE) }.ok() {
            tracing::info!(target: "owncord_platform", error = %e, "no Media Foundation");
            // SAFETY: matches the successful `CoInitializeEx` above.
            unsafe { CoUninitialize() };
            return Err(CameraError::Unsupported);
        }
        Ok(Self {
            _thread: std::marker::PhantomData,
        })
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        if let Ok(functions) = Functions::get() {
            // SAFETY: matches the start in `new`.
            let _ = unsafe { (functions.shutdown)() };
        }
        // SAFETY: matches the `CoInitializeEx` in `new`, on the same thread.
        unsafe { CoUninitialize() };
    }
}

fn attributes() -> Result<IMFAttributes, CameraError> {
    let mut made = None;
    // SAFETY: `made` is valid for the call, which stores an owned interface.
    unsafe { (Functions::get()?.create_attributes)(&raw mut made, 2) }
        .ok()
        .map_err(reason)?;
    made.ok_or(CameraError::Failed)
}

/// Every camera Windows lists.
fn listed() -> Result<Vec<IMFActivate>, CameraError> {
    let want = attributes()?;
    let (key, cameras) = (
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    );
    // SAFETY: both ids live through the call.
    unsafe { want.SetGUID(&raw const key, &raw const cameras) }.map_err(reason)?;
    let mut found: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0;
    let enumerate = Functions::get()?.enum_device_sources;
    // SAFETY: the pointers are valid for the call, which stores an array of
    // `count` owned interfaces that the caller frees.
    unsafe { enumerate(want.as_raw(), &raw mut found, &raw mut count) }
        .ok()
        .map_err(reason)?;
    if found.is_null() {
        return Ok(Vec::new());
    }
    let count = usize::try_from(count).unwrap_or(0);
    // SAFETY: the array holds `count` initialised entries and nothing else
    // refers to it until it is freed.
    let entries = unsafe { std::slice::from_raw_parts_mut(found, count) };
    let devices = entries.iter_mut().filter_map(Option::take).collect();
    // SAFETY: allocated by the call above for the caller to free; every
    // interface was moved out.
    unsafe { CoTaskMemFree(Some(found.cast())) };
    Ok(devices)
}

/// A text attribute of a device.
fn text(device: &IMFActivate, key: GUID) -> Option<String> {
    let mut value = PWSTR::null();
    let mut length = 0;
    // SAFETY: the pointers are valid for the call, which stores a string the
    // caller frees.
    unsafe { device.GetAllocatedString(&raw const key, &raw mut value, &raw mut length) }.ok()?;
    if value.is_null() {
        return None;
    }
    // SAFETY: a valid null-terminated string on success.
    let units = unsafe { value.as_wide() };
    let text = String::from_utf16_lossy(units);
    // SAFETY: allocated by the call above; `text` is a copy.
    unsafe { CoTaskMemFree(Some(value.0.cast_const().cast())) };
    (!text.is_empty()).then_some(text)
}

fn id(device: &IMFActivate) -> Option<String> {
    text(
        device,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
    )
}

pub(super) fn cameras() -> Result<Vec<CameraDevice>, CameraError> {
    let _started = Started::new()?;
    let devices = listed()?;
    Ok(devices
        .iter()
        .filter_map(|d| {
            let id = id(d)?;
            Some(CameraDevice {
                name: text(d, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).unwrap_or_else(|| id.clone()),
                id,
                // Windows lists face-unlock sensors under a class of its own.
                infrared: false,
            })
        })
        .collect())
}

/// Two numbers of a media type packed in one, such as its size.
fn pair(media: &IMFMediaType, key: GUID) -> Option<(u32, u32)> {
    // SAFETY: the id lives through the call.
    let packed = unsafe { media.GetUINT64(&raw const key) }.ok()?;
    Some((
        u32::try_from(packed >> 32).ok()?,
        u32::try_from(packed & 0xFFFF_FFFF).ok()?,
    ))
}

fn guid(media: &IMFMediaType, key: GUID) -> Option<GUID> {
    // SAFETY: the id lives through the call.
    unsafe { media.GetGUID(&raw const key) }.ok()
}

/// What a camera's read ended with.
enum Event {
    /// A picture's bytes, and whether the format changed with it.
    Picture { nv12: Vec<u8>, changed: bool },
    /// A read without a picture.
    Nothing { changed: bool },
    /// No more reads.
    End(CameraError),
}

/// Copies a picture out on Media Foundation's thread and sends it on.
#[implement(IMFSourceReaderCallback)]
struct Reads {
    events: SyncSender<Event>,
}

impl IMFSourceReaderCallback_Impl for Reads_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _stream: u32,
        flags: u32,
        _timestamp: i64,
        sample: Ref<'_, IMFSample>,
    ) -> windows::core::Result<()> {
        let changed = flags & CHANGED != 0;
        let event = if status.is_err() {
            Event::End(reason(status.into()))
        } else if flags & (ERROR | END) != 0 {
            Event::End(CameraError::Gone)
        } else {
            match sample.as_ref().map(bytes) {
                Some(Ok(nv12)) => Event::Picture { nv12, changed },
                Some(Err(e)) => Event::End(reason(e)),
                None => Event::Nothing { changed },
            }
        };
        // One read is out at a time and the queue holds two.
        let _ = self.events.try_send(event);
        Ok(())
    }

    fn OnFlush(&self, _stream: u32) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnEvent(&self, _stream: u32, _event: Ref<'_, IMFMediaEvent>) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Unlocks a locked buffer.
struct Locked<'a>(&'a IMFMediaBuffer);

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: made right after a successful `Lock` of this buffer.
        let _ = unsafe { self.0.Unlock() };
    }
}

/// A copy of a sample's bytes.
fn bytes(sample: &IMFSample) -> windows::core::Result<Vec<u8>> {
    // SAFETY: a plain call on a live sample.
    let buffer = unsafe { sample.ConvertToContiguousBuffer() }?;
    let mut start = std::ptr::null_mut();
    let mut length = 0;
    // SAFETY: both pointers are valid for the call; unlocked by `Locked`.
    unsafe { buffer.Lock(&raw mut start, None, Some(&raw mut length)) }?;
    let _locked = Locked(&buffer);
    if start.is_null() {
        return Ok(Vec::new());
    }
    let length = usize::try_from(length).unwrap_or(0);
    // SAFETY: the locked buffer holds `length` valid bytes until `_locked`
    // drops, after the copy.
    let data = unsafe { std::slice::from_raw_parts(start, length) };
    Ok(data.to_vec())
}

/// The layout of the pictures that come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
    size: (u32, u32),
    /// Bytes per row as the format says, when it does.
    stride: Option<usize>,
}

impl Layout {
    fn of(reader: &IMFSourceReader) -> Option<Self> {
        // SAFETY: a plain call on a live reader.
        let media = unsafe { reader.GetCurrentMediaType(VIDEO) }.ok()?;
        let key = MF_MT_DEFAULT_STRIDE;
        // SAFETY: the id lives through the call.
        let stride = unsafe { media.GetUINT32(&raw const key) }.ok();
        Some(Self {
            size: pair(&media, MF_MT_FRAME_SIZE)?,
            stride: stride.and_then(|s| usize::try_from(s).ok()),
        })
    }

    /// The picture in `nv12`. A buffer without padding has rows as long as
    /// the picture is wide, whatever the format says; one with padding can
    /// also hold more rows than the picture (1088 for 1080), and the colour
    /// follows after all of them.
    fn frame<'a>(&self, nv12: &'a [u8]) -> Option<CameraFrame<'a>> {
        let side = |v: u32| usize::try_from(v).ok();
        let (width, height) = (side(self.size.0)?, side(self.size.1)?);
        let tight = width.checked_mul(height.checked_add(height.div_ceil(2))?)?;
        let stride = match self.stride {
            Some(stride) if nv12.len() != tight && stride >= width => stride,
            _ => width.next_multiple_of(2),
        };
        let rows = if nv12.len() == tight {
            height
        } else {
            nv12.len().checked_mul(2)? / stride.checked_mul(3)?.max(1)
        };
        let (y, uv) = nv12.split_at_checked(stride.checked_mul(rows)?)?;
        CameraFrame::new(
            self.size,
            y,
            stride,
            Chroma::Interleaved {
                uv,
                uv_stride: stride,
            },
        )
    }
}

/// An open camera. Fields drop in this order: the reader before the source
/// it reads, and Media Foundation last.
pub(super) struct Reader {
    reader: IMFSourceReader,
    /// Shut down when this is dropped, which frees the device.
    source: Option<IMFMediaSource>,
    events: Receiver<Event>,
    layout: Layout,
    /// A read is under way.
    reading: bool,
    _started: Started,
}

/// A reader, what it tells and the layout of its pictures.
type Made = (IMFSourceReader, Receiver<Event>, Layout);

/// A reader that `make` creates with the attributes given to it, set to the
/// best mode for `request`, giving NV12.
fn read(
    request: &CameraRequest,
    make: impl FnOnce(&IMFAttributes) -> windows::core::Result<IMFSourceReader>,
) -> Result<Made, CameraError> {
    let (tx, events) = mpsc::sync_channel(2);
    let callback: IMFSourceReaderCallback = Reads { events: tx }.into();
    let attributes = attributes()?;
    let key = MF_SOURCE_READER_ASYNC_CALLBACK;
    // SAFETY: the id lives through the call, which keeps a reference to the
    // callback.
    unsafe { attributes.SetUnknown(&raw const key, &callback) }.map_err(reason)?;
    // Decodes JPEG and converts every raw format to the one asked for.
    let key = MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING;
    // SAFETY: the id lives through the call.
    unsafe { attributes.SetUINT32(&raw const key, 1) }.map_err(reason)?;
    let reader = make(&attributes).map_err(reason)?;
    // SAFETY: a plain call on a live reader.
    unsafe { reader.SetStreamSelection(ALL, false) }.map_err(reason)?;
    // SAFETY: as above.
    unsafe { reader.SetStreamSelection(VIDEO, true) }.map_err(reason)?;
    let size = set_mode(&reader, request);
    set_nv12(&reader, size)?;
    let layout = Layout::of(&reader).ok_or(CameraError::Failed)?;
    Ok((reader, events, layout))
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(source) = &self.source {
            // SAFETY: a plain call on a live source; ends the reads.
            let _ = unsafe { source.Shutdown() };
        }
    }
}

impl Reader {
    pub(super) fn open(id_wanted: &str, request: &CameraRequest) -> Result<Self, CameraError> {
        let started = Started::new()?;
        // `started` ends last, also when something here fails: the source
        // must be shut down while Media Foundation still runs.
        let device = listed()?
            .into_iter()
            .find(|d| id(d).as_deref() == Some(id_wanted))
            .ok_or(CameraError::Gone)?;
        // SAFETY: a plain call on a live activation object.
        let source: IMFMediaSource = unsafe { device.ActivateObject() }.map_err(reason)?;
        let create = Functions::get()?.create_source_reader;
        let made = read(request, |attributes| {
            let mut reader = None;
            // SAFETY: both interfaces are live, and `reader` is valid for the
            // call, which stores an owned interface.
            unsafe { create(source.as_raw(), attributes.as_raw(), &raw mut reader) }.ok()?;
            reader.ok_or_else(Error::empty)
        });
        match made {
            Ok(made) => Ok(Self::new(made, Some(source), started)),
            Err(e) => {
                // SAFETY: a plain call on a live source; frees the device.
                let _ = unsafe { source.Shutdown() };
                Err(e)
            }
        }
    }

    fn new(made: Made, source: Option<IMFMediaSource>, started: Started) -> Self {
        let (reader, events, layout) = made;
        Self {
            reader,
            source,
            events,
            layout,
            reading: false,
            _started: started,
        }
    }

    pub(super) fn next(
        &mut self,
        wait: Duration,
        take: &mut dyn FnMut(CameraFrame<'_>),
    ) -> Result<bool, CameraError> {
        let until = Instant::now() + wait;
        loop {
            if !self.reading {
                // SAFETY: in asynchronous mode every pointer is absent; the
                // answer comes through the callback.
                unsafe { self.reader.ReadSample(VIDEO, 0, None, None, None, None) }
                    .map_err(reason)?;
                self.reading = true;
            }
            let left = until.saturating_duration_since(Instant::now());
            let event = match self.events.recv_timeout(left) {
                Ok(event) => event,
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(false),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(CameraError::Gone),
            };
            self.reading = false;
            let (nv12, changed) = match event {
                Event::Picture { nv12, changed } => (Some(nv12), changed),
                Event::Nothing { changed } => (None, changed),
                Event::End(e) => return Err(e),
            };
            if changed {
                self.layout = Layout::of(&self.reader).ok_or(CameraError::Failed)?;
            }
            if let Some(frame) = nv12.as_deref().and_then(|b| self.layout.frame(b)) {
                take(frame);
                return Ok(true);
            }
            if left.is_zero() {
                return Ok(false);
            }
        }
    }
}

/// Puts the camera in the best mode it lists for `request` and says its
/// size; `None` when it lists none, or refuses it: then the reader picks.
fn set_mode(reader: &IMFSourceReader, request: &CameraRequest) -> Option<(u32, u32)> {
    let mut modes = Vec::new();
    for index in 0.. {
        // SAFETY: a plain call on a live reader; fails past the last type.
        let Ok(media) = (unsafe { reader.GetNativeMediaType(VIDEO, index) }) else {
            break;
        };
        let (Some((width, height)), Some((rate, per))) = (
            pair(&media, MF_MT_FRAME_SIZE),
            pair(&media, MF_MT_FRAME_RATE),
        ) else {
            continue;
        };
        let format = guid(&media, MF_MT_SUBTYPE);
        // A camera's own H.264 costs a decoder with a delay.
        if width == 0 || height == 0 || format == Some(MFVideoFormat_H264) {
            continue;
        }
        let mode = Mode {
            width,
            height,
            millirate: Mode::millirate(rate, per),
            jpeg: format == Some(MFVideoFormat_MJPG),
        };
        modes.push((mode, media));
    }
    let all: Vec<_> = modes.iter().map(|(mode, _)| *mode).collect();
    let best = pick_mode(&all, request)?;
    let (_, media) = modes.iter().find(|(mode, _)| *mode == best)?;
    let reader: IMFSourceReaderEx = reader.cast().ok()?;
    // SAFETY: a plain call on live interfaces.
    unsafe { reader.SetNativeMediaType(VIDEO, media) }.ok()?;
    Some((best.width, best.height))
}

/// Asks the reader for NV12, in `size` when the camera has one.
fn set_nv12(reader: &IMFSourceReader, size: Option<(u32, u32)>) -> Result<(), CameraError> {
    let mut media = None;
    // SAFETY: `media` is valid for the call, which stores an owned interface.
    unsafe { (Functions::get()?.create_media_type)(&raw mut media) }
        .ok()
        .map_err(reason)?;
    let media = media.ok_or(CameraError::Failed)?;
    let (major, video) = (MF_MT_MAJOR_TYPE, MFMediaType_Video);
    // SAFETY: both ids live through the call.
    unsafe { media.SetGUID(&raw const major, &raw const video) }.map_err(reason)?;
    let (sub, nv12) = (MF_MT_SUBTYPE, MFVideoFormat_NV12);
    // SAFETY: both ids live through the call.
    unsafe { media.SetGUID(&raw const sub, &raw const nv12) }.map_err(reason)?;
    if let Some((width, height)) = size {
        let key = MF_MT_FRAME_SIZE;
        let packed = (u64::from(width) << 32) | u64::from(height);
        // SAFETY: the id lives through the call.
        unsafe { media.SetUINT64(&raw const key, packed) }.map_err(reason)?;
    }
    // SAFETY: a plain call on live interfaces.
    unsafe { reader.SetCurrentMediaType(VIDEO, None, &media) }.map_err(reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Media::MediaFoundation::MFCreateSourceReaderFromURL;
    use windows::core::HSTRING;

    #[test]
    fn a_padded_picture_finds_its_colour() {
        let layout = |size, stride| Layout { size, stride };
        let at = |layout: Layout, len: usize| {
            let nv12 = vec![0; len];
            layout.frame(&nv12).map(|f| match f.chroma {
                Chroma::Interleaved { uv, uv_stride } => {
                    (f.y_stride, f.y.len(), uv.len(), uv_stride)
                }
                Chroma::Planar { .. } => (0, 0, 0, 0),
            })
        };
        // Tight, whatever the stride says.
        let full = 1920 * 1080 * 3 / 2;
        let tight = Some((1920, 1920 * 1080, 1920 * 540, 1920));
        assert_eq!(at(layout((1920, 1080), Some(2048)), full), tight);
        assert_eq!(at(layout((1920, 1080), None), full), tight);
        // Rows to 2048 bytes and 1088 rows.
        assert_eq!(
            at(layout((1920, 1080), Some(2048)), 2048 * 1088 * 3 / 2),
            Some((2048, 2048 * 1088, 2048 * 544, 2048))
        );
        assert_eq!(at(layout((1920, 1080), None), full - 1920), None);
        assert_eq!(at(layout((0, 0), None), 0), None);
    }

    /// An uncompressed AVI of `pictures` white pictures.
    fn avi((width, height): (u32, u32), pictures: u32) -> Vec<u8> {
        let image = (width * 3).next_multiple_of(4) * height;
        let chunk = |tag: &[u8; 4], data: &[u8]| {
            let mut out = tag.to_vec();
            out.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
            out.extend(data);
            out.resize(out.len().next_multiple_of(2), 0);
            out
        };
        let list = |kind: &[u8; 4], items: &[Vec<u8>]| {
            chunk(b"LIST", &[kind.to_vec(), items.concat()].concat())
        };
        let words =
            |values: &[u32]| -> Vec<u8> { values.iter().flat_map(|v| v.to_le_bytes()).collect() };
        let main = words(&[
            33_333,
            image * 30,
            0,
            0x10,
            pictures,
            0,
            1,
            image,
            width,
            height,
            0,
            0,
            0,
            0,
        ]);
        let stream = [
            b"vidsDIB ".to_vec(),
            words(&[0, 0, 0, 1, 30, 0, pictures, image, u32::MAX, 0]),
            // The frame rectangle, 16 bits a side.
            words(&[0, width | (height << 16)]),
        ]
        .concat();
        let format = words(&[40, width, height, 1 | (24 << 16), 0, image, 0, 0, 0, 0]);
        let white = chunk(b"00db", &vec![0xFF; usize::try_from(image).unwrap()]);
        let mut index = Vec::new();
        for i in 0..pictures {
            index.extend(b"00db");
            index.extend(words(&[0x10, 4 + i * (image + 8), image]));
        }
        let body = [
            b"AVI ".to_vec(),
            list(
                b"hdrl",
                &[
                    chunk(b"avih", &main),
                    list(b"strl", &[chunk(b"strh", &stream), chunk(b"strf", &format)]),
                ],
            ),
            list(b"movi", &vec![white; usize::try_from(pictures).unwrap()]),
            chunk(b"idx1", &index),
        ]
        .concat();
        chunk(b"RIFF", &body)
    }

    #[test]
    fn zz_temporary_diagnosis() {
        use windows::Win32::Media::MediaFoundation::{
            MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_VERSION,
        };
        let _ = MF_VERSION;
        let _started = Started::new().unwrap();
        let path = std::env::temp_dir().join(format!("owncord-diag-{}.avi", std::process::id()));
        std::fs::write(&path, avi((322, 242), 3)).unwrap();
        let url = HSTRING::from(path.as_os_str());
        for (label, advanced, simple, asynchronous) in [
            ("plain", false, false, false),
            ("async", false, false, true),
            ("simple", false, true, false),
            ("advanced", true, false, false),
            ("advanced async", true, false, true),
        ] {
            let attributes = attributes().unwrap();
            let (tx, _events) = mpsc::sync_channel(2);
            let callback: IMFSourceReaderCallback = Reads { events: tx }.into();
            let (a, b, c) = (
                MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
                MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
                MF_SOURCE_READER_ASYNC_CALLBACK,
            );
            if advanced {
                // SAFETY: diagnosis.
                unsafe { attributes.SetUINT32(&raw const a, 1) }.unwrap();
            }
            if simple {
                // SAFETY: diagnosis.
                unsafe { attributes.SetUINT32(&raw const b, 1) }.unwrap();
            }
            if asynchronous {
                // SAFETY: diagnosis.
                unsafe { attributes.SetUnknown(&raw const c, &callback) }.unwrap();
            }
            // SAFETY: diagnosis.
            let reader = match unsafe { MFCreateSourceReaderFromURL(&url, &attributes) } {
                Ok(r) => r,
                Err(e) => {
                    println!("{label}: create {e:?}");
                    continue;
                }
            };
            for i in 0..4 {
                // SAFETY: diagnosis.
                match unsafe { reader.GetNativeMediaType(VIDEO, i) } {
                    Ok(m) => println!("{label}: native {i} {:?}", guid(&m, MF_MT_SUBTYPE)),
                    Err(e) => {
                        println!("{label}: native {i} {e:?}");
                        break;
                    }
                }
            }
            for size in [None, Some((322, 242))] {
                println!("{label}: nv12 {size:?} {:?}", set_nv12(&reader, size));
            }
        }
        let ask = "Get-WindowsFeature *Media* | Format-Table Name,InstallState; \
             Get-Item C:/Windows/System32/mf*.dll,C:/Windows/System32/ms*vid*.dll \
             | Format-Table Name,Length";
        let out = std::process::Command::new("powershell")
            .args(["-Command", ask])
            .output()
            .unwrap();
        println!("{}", String::from_utf8_lossy(&out.stdout));
        panic!("diagnosis");
    }

    /// The reader, the conversion and the end of the stream on a file, since
    /// a build machine has no camera.
    #[test]
    fn pictures_come_out_whole_until_the_source_ends() {
        let started = Started::new().unwrap();
        let path = std::env::temp_dir().join(format!("owncord-camera-{}.avi", std::process::id()));
        std::fs::write(&path, avi((322, 242), 3)).unwrap();
        let request = CameraRequest {
            device: None,
            width: 640,
            height: 360,
            fps: 30,
        };
        let url = HSTRING::from(path.as_os_str());
        let made = read(&request, |attributes| {
            // SAFETY: the path and the attributes live through the call.
            unsafe { MFCreateSourceReaderFromURL(&url, attributes) }
        });
        let mut reader = Reader::new(made.unwrap(), None, started);
        let mut seen = 0;
        let end = loop {
            let mut size = None;
            match reader.next(Duration::from_secs(10), &mut |frame| {
                assert!(frame.y[0] > 200, "white: {}", frame.y[0]);
                size = Some((frame.width, frame.height));
            }) {
                Ok(true) => assert_eq!(size, Some((322, 242))),
                Ok(false) => panic!("no picture in time"),
                Err(e) => break e,
            }
            seen += 1;
        };
        drop(reader);
        let _ = std::fs::remove_file(&path);
        assert_eq!((seen, end), (3, CameraError::Gone));
    }
}
