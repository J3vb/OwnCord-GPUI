//! The encoder's events, taken on a thread of Media Foundation.

use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::Media::MediaFoundation::{
    IMFAsyncCallback, IMFAsyncCallback_Impl, IMFAsyncResult, IMFMediaEventGenerator, IMFTransform,
    METransformHaveOutput, METransformNeedInput,
};
use windows::core::{Error, Interface, Ref, Result, implement};

use windows_core::IUnknownImpl;

use crate::screen::{Link, lock};

/// What the encoder said and nobody acted on yet.
#[derive(Debug, Default)]
pub(super) struct Told {
    pub(super) wants: usize,
    pub(super) finished: usize,
    pub(super) broken: Option<Error>,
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

pub(super) fn listen(transform: &IMFTransform, link: &Arc<Link>) -> Result<Arc<Mutex<Told>>> {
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
