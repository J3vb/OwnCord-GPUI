//! `AVAudioSession`, and the question whether the app may record.
#![expect(
    deprecated,
    reason = "what follows the record permission of the session is not there before iOS 17, and the app starts on 15"
)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_avf_audio::{
    AVAudioSession, AVAudioSessionCategoryAmbient, AVAudioSessionCategoryOptions,
    AVAudioSessionCategoryPlayAndRecord, AVAudioSessionCategoryPlayback,
    AVAudioSessionRecordPermission, AVAudioSessionSetActiveOptions,
};

use super::{SoundUse, Step};

/// How long the user may take over the question whether the app may record.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);

/// How often [`may_record`] looks for the answer.
const LOOK_EVERY: Duration = Duration::from_millis(100);

fn session() -> Retained<AVAudioSession> {
    // SAFETY: the shared session is there for as long as the app runs, and
    // may be asked for from every thread.
    unsafe { AVAudioSession::sharedInstance() }
}

pub(super) fn run(step: Step) {
    let done = match step {
        Step::Open(sound) => open(sound),
        // SAFETY: takes no pointers of ours.
        Step::GiveBack => unsafe {
            session().setActive_withOptions_error(
                false,
                AVAudioSessionSetActiveOptions::NotifyOthersOnDeactivation,
            )
        }
        .map_err(|e| e.code()),
    };
    if let Err(code) = done {
        tracing::warn!(?step, code, "the sound session did not change");
    }
}

/// Asks for a session that plays beside the sound of other apps. One that is
/// set already is left alone: setting it anew makes the system report a
/// change of route to every stream that runs.
fn open(sound: SoundUse) -> Result<(), isize> {
    let session = session();
    // SAFETY: constants of the system's library, which is linked.
    let (category, options) = unsafe {
        match sound {
            SoundUse::Notice => (
                AVAudioSessionCategoryAmbient,
                AVAudioSessionCategoryOptions::MixWithOthers,
            ),
            SoundUse::Listen => (
                AVAudioSessionCategoryPlayback,
                AVAudioSessionCategoryOptions::MixWithOthers,
            ),
            SoundUse::Talk => (
                AVAudioSessionCategoryPlayAndRecord,
                AVAudioSessionCategoryOptions::MixWithOthers
                    | AVAudioSessionCategoryOptions::DefaultToSpeaker
                    | AVAudioSessionCategoryOptions::AllowBluetoothHFP,
            ),
        }
    };
    let Some(category) = category else {
        return Ok(());
    };
    // SAFETY: only reads a property of the session.
    let now = unsafe { session.category() };
    // SAFETY: only reads a property of the session.
    let with = unsafe { session.categoryOptions() };
    if &*now != category || with != options {
        // SAFETY: a category of the system with options that belong to it.
        unsafe { session.setCategory_withOptions_error(category, options) }
            .map_err(|e| e.code())?;
    }
    // SAFETY: takes no pointers of ours.
    unsafe { session.setActive_error(true) }.map_err(|e| e.code())
}

/// Whether the user still has to say if the app may record. The first time,
/// this makes the system ask, over the app. A recording that started before
/// the answer would stay silent after it.
#[must_use]
pub fn asking() -> bool {
    static ASKED: AtomicBool = AtomicBool::new(false);

    let session = session();
    // SAFETY: only reads a property of the session.
    let answer = unsafe { session.recordPermission() };
    if answer != AVAudioSessionRecordPermission::Undetermined {
        return false;
    }
    if !ASKED.swap(true, Ordering::AcqRel) {
        // The session itself has the answer afterwards.
        let answered = RcBlock::new(|_: Bool| ASKED.store(false, Ordering::Release));
        // SAFETY: the system keeps the block for as long as it needs it, and
        // the block may run on every thread: all it touches is an atomic.
        unsafe { session.requestRecordPermission(&answered) };
    }
    true
}

/// Whether the app may record. Waits while the user is asked, a minute at
/// most, so call it from a thread of your own.
#[expect(
    clippy::disallowed_methods,
    reason = "the system answers on a thread of its own, and the recorder that waits has no runtime"
)]
#[must_use]
pub fn may_record() -> bool {
    let until = Instant::now() + ANSWER_WITHIN;
    while asking() {
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(LOOK_EVERY);
    }
    // SAFETY: only reads a property of the session.
    unsafe { session().recordPermission() == AVAudioSessionRecordPermission::Granted }
}
