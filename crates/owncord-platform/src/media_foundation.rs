//! Media Foundation, for the cameras and the shared screens. Its functions
//! are looked up when they are first needed: the N editions of Windows come
//! without it, and a program that names it in its import table does not start
//! there (G-649).

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaType, IMFSample,
    MF_VERSION, MFSTARTUP_LITE, MFT_REGISTER_TYPE_INFO,
};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{BOOL, Error, GUID, HRESULT, PCSTR, PCWSTR, PWSTR, Result, s, w};

pub(crate) type Address = unsafe extern "system" fn() -> isize;

/// A function of a library in the system folder.
pub(crate) fn address(library: PCWSTR, name: PCSTR) -> Result<Address> {
    // SAFETY: the name is a literal; a library of the system folder, which
    // stays loaded.
    let library = unsafe { LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }?;
    // SAFETY: a live library and a literal.
    unsafe { GetProcAddress(library, name) }.ok_or_else(Error::from_thread)
}

type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;
type CreateAttributes = unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT;
type CreateMediaType = unsafe extern "system" fn(*mut Option<IMFMediaType>) -> HRESULT;
type CreateSample = unsafe extern "system" fn(*mut Option<IMFSample>) -> HRESULT;
type CreateMemoryBuffer =
    unsafe extern "system" fn(u32, u32, *mut Option<IMFMediaBuffer>) -> HRESULT;
type CreateSurfaceBuffer = unsafe extern "system" fn(
    *const GUID,
    *mut c_void,
    u32,
    BOOL,
    *mut Option<IMFMediaBuffer>,
) -> HRESULT;
type CreateDeviceManager =
    unsafe extern "system" fn(*mut u32, *mut Option<IMFDXGIDeviceManager>) -> HRESULT;
type EnumTransforms = unsafe extern "system" fn(
    GUID,
    u32,
    *const MFT_REGISTER_TYPE_INFO,
    *const MFT_REGISTER_TYPE_INFO,
    *mut *mut Option<IMFActivate>,
    *mut u32,
) -> HRESULT;

/// As [`EnumTransforms`], for one graphics card.
type EnumTransformsOf = unsafe extern "system" fn(
    GUID,
    u32,
    *const MFT_REGISTER_TYPE_INFO,
    *const MFT_REGISTER_TYPE_INFO,
    *mut c_void,
    *mut *mut Option<IMFActivate>,
    *mut u32,
) -> HRESULT;

/// The functions used.
pub(crate) struct Functions {
    startup: Startup,
    shutdown: Shutdown,
    pub(crate) create_attributes: CreateAttributes,
    pub(crate) create_media_type: CreateMediaType,
    pub(crate) create_sample: CreateSample,
    /// Bytes, and the alignment as a mask.
    pub(crate) create_memory_buffer: CreateMemoryBuffer,
    pub(crate) create_surface_buffer: CreateSurfaceBuffer,
    pub(crate) create_device_manager: CreateDeviceManager,
    pub(crate) enum_transforms: EnumTransforms,
    /// From Windows 10 1703 on.
    pub(crate) enum_transforms_of: Option<EnumTransformsOf>,
}

impl Functions {
    fn load() -> Result<Self> {
        let find = |name| address(w!("mfplat.dll"), name);
        let startup = find(s!("MFStartup"))?;
        let shutdown = find(s!("MFShutdown"))?;
        let attributes = find(s!("MFCreateAttributes"))?;
        let media_type = find(s!("MFCreateMediaType"))?;
        let sample = find(s!("MFCreateSample"))?;
        let memory = find(s!("MFCreateAlignedMemoryBuffer"))?;
        let surface = find(s!("MFCreateDXGISurfaceBuffer"))?;
        let manager = find(s!("MFCreateDXGIDeviceManager"))?;
        let transforms = find(s!("MFTEnumEx"))?;
        let transforms_of = find(s!("MFTEnum2")).ok();
        Ok(Self {
            // SAFETY: the documented signature of the function; an owned
            // interface that comes back is an `Option` of it.
            startup: unsafe { std::mem::transmute::<Address, Startup>(startup) },
            // SAFETY: as above.
            shutdown: unsafe { std::mem::transmute::<Address, Shutdown>(shutdown) },
            // SAFETY: as above.
            create_attributes: unsafe {
                std::mem::transmute::<Address, CreateAttributes>(attributes)
            },
            // SAFETY: as above.
            create_media_type: unsafe {
                std::mem::transmute::<Address, CreateMediaType>(media_type)
            },
            // SAFETY: as above.
            create_sample: unsafe { std::mem::transmute::<Address, CreateSample>(sample) },
            // SAFETY: as above.
            create_memory_buffer: unsafe {
                std::mem::transmute::<Address, CreateMemoryBuffer>(memory)
            },
            // SAFETY: as above.
            create_surface_buffer: unsafe {
                std::mem::transmute::<Address, CreateSurfaceBuffer>(surface)
            },
            // SAFETY: as above.
            create_device_manager: unsafe {
                std::mem::transmute::<Address, CreateDeviceManager>(manager)
            },
            // SAFETY: as above.
            enum_transforms: unsafe { std::mem::transmute::<Address, EnumTransforms>(transforms) },
            enum_transforms_of: transforms_of.map(|found| {
                // SAFETY: as above.
                unsafe { std::mem::transmute::<Address, EnumTransformsOf>(found) }
            }),
        })
    }

    /// The functions, or `None` on a Windows without them.
    pub(crate) fn get() -> Option<&'static Self> {
        static FUNCTIONS: OnceLock<Option<Functions>> = OnceLock::new();
        FUNCTIONS
            .get_or_init(|| {
                Self::load()
                    .inspect_err(|e| {
                        tracing::info!(target: "owncord_platform", error = %e, "no Media Foundation");
                    })
                    .ok()
            })
            .as_ref()
    }
}

/// Why Media Foundation does not run on a thread.
pub(crate) enum NotStarted {
    /// This Windows comes without it.
    Missing,
    /// COM did not start.
    Com(Error),
}

/// Media Foundation, started on this thread for as long as this lives.
pub(crate) struct Started {
    /// COM and Media Foundation are per thread and per process: this value
    /// stays on its thread.
    _thread: std::marker::PhantomData<*const ()>,
}

impl Started {
    pub(crate) fn new() -> std::result::Result<Self, NotStarted> {
        let functions = Functions::get().ok_or(NotStarted::Missing)?;
        // SAFETY: a plain call; undone in `Drop` when it succeeded.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(NotStarted::Com)?;
        // SAFETY: a plain call, after COM started; undone in `Drop`.
        if let Err(e) = unsafe { (functions.startup)(MF_VERSION, MFSTARTUP_LITE) }.ok() {
            tracing::info!(target: "owncord_platform", error = %e, "no Media Foundation");
            // SAFETY: matches the successful `CoInitializeEx` above.
            unsafe { CoUninitialize() };
            return Err(NotStarted::Missing);
        }
        Ok(Self {
            _thread: std::marker::PhantomData,
        })
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        if let Some(functions) = Functions::get() {
            // SAFETY: matches the start in `new`.
            let _ = unsafe { (functions.shutdown)() };
        }
        // SAFETY: matches the `CoInitializeEx` in `new`, on the same thread.
        unsafe { CoUninitialize() };
    }
}

/// Moves the entries out of an array Windows made, and frees it.
///
/// # Safety
///
/// `found` is null or an array of `count` initialised entries, allocated with
/// `CoTaskMemAlloc` for the caller to free, that nothing else refers to.
pub(crate) unsafe fn taken(found: *mut Option<IMFActivate>, count: u32) -> Vec<IMFActivate> {
    if found.is_null() {
        return Vec::new();
    }
    let count = usize::try_from(count).unwrap_or(0);
    // SAFETY: the caller's promise.
    let entries = unsafe { std::slice::from_raw_parts_mut(found, count) };
    let taken = entries.iter_mut().filter_map(Option::take).collect();
    // SAFETY: the caller's promise; every interface was moved out.
    unsafe { CoTaskMemFree(Some(found.cast())) };
    taken
}

/// A text attribute of a device or an encoder.
pub(crate) fn text(device: &IMFActivate, key: GUID) -> Option<String> {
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

/// Unlocks a locked buffer.
struct Locked<'a>(&'a IMFMediaBuffer);

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: made right after a successful `Lock` of this buffer.
        let _ = unsafe { self.0.Unlock() };
    }
}

/// A copy of a sample's bytes.
pub(crate) fn bytes(sample: &IMFSample) -> Result<Vec<u8>> {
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

/// A buffer of `size` bytes, holding `data` at its start.
pub(crate) fn buffer(size: usize, align: u32, data: &[u8]) -> Result<IMFMediaBuffer> {
    let functions = Functions::get().ok_or_else(Error::empty)?;
    let size = size.max(data.len());
    let length = |n: usize| u32::try_from(n).map_err(|_| Error::empty());
    let mut made = None;
    // SAFETY: `made` is valid for the call, which stores an owned interface.
    unsafe { (functions.create_memory_buffer)(length(size)?, align, &raw mut made) }.ok()?;
    let buffer = made.ok_or_else(Error::empty)?;
    if !data.is_empty() {
        let mut start = std::ptr::null_mut();
        // SAFETY: the pointer is valid for the call; unlocked by `Locked`.
        unsafe { buffer.Lock(&raw mut start, None, None) }?;
        let _locked = Locked(&buffer);
        if start.is_null() {
            return Err(Error::empty());
        }
        // SAFETY: the locked buffer is new, apart from `data`, and holds at
        // least as many bytes.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), start, data.len()) };
    }
    // SAFETY: a plain call on a live buffer of at least this size.
    unsafe { buffer.SetCurrentLength(length(data.len())?) }?;
    Ok(buffer)
}

/// An empty media type.
pub(crate) fn media_type() -> Result<IMFMediaType> {
    let functions = Functions::get().ok_or_else(Error::empty)?;
    let mut made = None;
    // SAFETY: `made` is valid for the call, which stores an owned interface.
    unsafe { (functions.create_media_type)(&raw mut made) }.ok()?;
    made.ok_or_else(Error::empty)
}

/// A sample holding `buffer`.
pub(crate) fn sample(buffer: &IMFMediaBuffer) -> Result<IMFSample> {
    let functions = Functions::get().ok_or_else(Error::empty)?;
    let mut made = None;
    // SAFETY: `made` is valid for the call, which stores an owned interface.
    unsafe { (functions.create_sample)(&raw mut made) }.ok()?;
    let sample = made.ok_or_else(Error::empty)?;
    // SAFETY: a plain call on live interfaces.
    unsafe { sample.AddBuffer(buffer) }?;
    Ok(sample)
}
