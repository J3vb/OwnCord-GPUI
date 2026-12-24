//! Windows' process loopback: a sound client of a device that does not
//! exist, which gives what the chosen processes play, whatever output they
//! play it on.

use std::mem::ManuallyDrop;
use std::sync::Arc;

use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK, AUDIOCLIENT_ACTIVATION_PARAMS,
    AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, ActivateAudioInterfaceAsync,
    IActivateAudioInterfaceAsyncOperation, IActivateAudioInterfaceCompletionHandler,
    IActivateAudioInterfaceCompletionHandler_Impl, IAudioCaptureClient, IAudioClient,
    PROCESS_LOOPBACK_MODE, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX,
};
use windows::Win32::System::Com::BLOB;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{HRESULT, IUnknown, Interface, Ref, Result, implement};

use crate::com::{Owned, size};

use super::super::again::Tell;
use super::super::rules::Blocks;
use super::super::{Event, RATE, SoundProblem, Stop};
use super::{Of, failed};

/// How long Windows may take to open the client, in milliseconds.
const OPEN_WAIT: u32 = 5_000;
/// The stop is looked at this often at least, in milliseconds.
const LOOK: u32 = 100;
/// `WAVE_FORMAT_IEEE_FLOAT`.
const FLOAT: u16 = 3;
/// Bytes of a sample for both channels.
const BOTH: u16 = 8;
/// 100 ms, in units of 100 ns.
const BUFFER: i64 = 1_000_000;

fn event() -> Result<Owned> {
    // SAFETY: an event without a name that resets itself, closed by `Owned`.
    unsafe { CreateEventW(None, false, false, None) }.map(Owned)
}

/// What the client is opened with. Windows may read it until it answers.
struct Asked {
    variant: ManuallyDrop<PROPVARIANT>,
    /// What `variant` points to.
    _params: Arc<AUDIOCLIENT_ACTIVATION_PARAMS>,
}

// SAFETY: nothing changes it after it was made, and the pointer in it leads
// to what it holds itself.
unsafe impl Send for Asked {}
// SAFETY: as above.
unsafe impl Sync for Asked {}

impl Asked {
    fn new(process: u32, mode: PROCESS_LOOPBACK_MODE) -> Self {
        let params = Arc::new(AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: process,
                    ProcessLoopbackMode: mode,
                },
            },
        });
        let blob = BLOB {
            cbSize: size::<AUDIOCLIENT_ACTIVATION_PARAMS>(),
            pBlobData: Arc::as_ptr(&params).cast_mut().cast(),
        };
        // Never dropped: that would free `params`, which is not COM's.
        let variant = ManuallyDrop::new(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_BLOB,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 { blob },
                }),
            },
        });
        Self {
            variant,
            _params: params,
        }
    }
}

/// Told when Windows opened the client, on a thread of Windows.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Opened {
    event: Arc<Owned>,
    /// Windows keeps this handler until it answers, also when nobody waits
    /// for that any more.
    _asked: Arc<Asked>,
}

impl IActivateAudioInterfaceCompletionHandler_Impl for Opened_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        // SAFETY: the event lives as long as this.
        unsafe { SetEvent(self.event.0) }
    }
}

struct Client {
    audio: IAudioClient,
    capture: IAudioCaptureClient,
    /// Set when there is sound.
    ready: Owned,
}

fn activate(of: &Of) -> core::result::Result<IAudioClient, SoundProblem> {
    let (process, mode) = match of {
        Of::Process(process, _) => (*process, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE),
        Of::Others => (
            std::process::id(),
            PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
        ),
    };
    let asked = Arc::new(Asked::new(process, mode));
    let event = Arc::new(event().map_err(failed("event"))?);
    let handler: IActivateAudioInterfaceCompletionHandler = Opened {
        event: Arc::clone(&event),
        _asked: Arc::clone(&asked),
    }
    .into();
    // SAFETY: the handler is a live object that any thread may use, and it
    // holds the parameters.
    let operation = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&raw const *asked.variant),
            &handler,
        )
    }
    .map_err(failed("open"))?;
    // SAFETY: a live event. When it is set too late, the handler still
    // holds it.
    if unsafe { WaitForSingleObject(event.0, OPEN_WAIT) } != WAIT_OBJECT_0 {
        tracing::info!(target: "owncord_platform", "app sound did not open in time");
        return Err(SoundProblem::Failed);
    }
    let (mut result, mut client) = (HRESULT(0), None::<IUnknown>);
    // SAFETY: the operation is done, and both places are valid.
    unsafe { operation.GetActivateResult(&raw mut result, &raw mut client) }
        .map_err(failed("answer"))?;
    result.ok().map_err(failed("result"))?;
    let client = client.ok_or(SoundProblem::Failed)?;
    client.cast().map_err(failed("client"))
}

impl Client {
    fn open(of: &Of) -> core::result::Result<Self, SoundProblem> {
        let audio = activate(of)?;
        // This client cannot say what it has: Windows converts to this.
        let format = WAVEFORMATEX {
            wFormatTag: FLOAT,
            nChannels: 2,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * u32::from(BOTH),
            nBlockAlign: BOTH,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM;
        // SAFETY: a new client and a whole description of the format.
        unsafe {
            audio.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                BUFFER,
                0,
                &raw const format,
                None,
            )
        }
        .map_err(failed("format"))?;
        let ready = event().map_err(failed("event"))?;
        // SAFETY: the event lives as long as the client, both in `Client`.
        unsafe { audio.SetEventHandle(ready.0) }.map_err(failed("signal"))?;
        // SAFETY: the client has its format.
        let capture = unsafe { audio.GetService() }.map_err(failed("capture"))?;
        // SAFETY: the client has its format and its event.
        unsafe { audio.Start() }.map_err(failed("start"))?;
        Ok(Self {
            audio,
            capture,
            ready,
        })
    }

    /// Everything that is there now.
    fn take(&self, blocks: &mut Blocks, tell: &mut Tell<'_>) -> Result<()> {
        // SAFETY: a started client, used on one thread.
        while unsafe { self.capture.GetNextPacketSize() }? != 0 {
            let (mut data, mut count, mut flags) = (std::ptr::null_mut::<u8>(), 0, 0);
            // SAFETY: as above; the places are valid.
            unsafe {
                self.capture
                    .GetBuffer(&raw mut data, &raw mut count, &raw mut flags, None, None)
            }?;
            let samples = count as usize * 2;
            let mut give = |block: &super::super::Block| tell(Event::Sound(block));
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0.cast_unsigned() != 0 || data.is_null() {
                blocks.push(std::iter::repeat_n(0.0, samples), &mut give);
            } else {
                // SAFETY: Windows gave this many samples in the format asked
                // for, aligned, and leaves them alone until they are given
                // back below.
                let sound = unsafe { std::slice::from_raw_parts(data.cast::<f32>(), samples) };
                blocks.push(sound.iter().copied(), &mut give);
            }
            // SAFETY: gives back exactly what was taken.
            unsafe { self.capture.ReleaseBuffer(count) }?;
        }
        Ok(())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: a started client.
        let _ = unsafe { self.audio.Stop() };
    }
}

pub(super) fn run(
    of: &Of,
    stop: &Stop,
    tell: &mut Tell<'_>,
) -> core::result::Result<(), SoundProblem> {
    let client = Client::open(of)?;
    tell(Event::Started);
    let mut blocks = Blocks::default();
    while !stop.stopped() {
        // SAFETY: a live event.
        let waited = unsafe { WaitForSingleObject(client.ready.0, LOOK) };
        if waited == WAIT_OBJECT_0 {
            client.take(&mut blocks, tell).map_err(failed("sound"))?;
        } else if waited != WAIT_TIMEOUT {
            return Err(SoundProblem::Failed);
        }
        if of.ended() {
            return Err(SoundProblem::Gone);
        }
    }
    Ok(())
}
