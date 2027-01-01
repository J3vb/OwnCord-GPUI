//! The sound session of the app on iOS. Until an app asks for a session that
//! records too, the system lists no microphone and plays its sound through
//! the earpiece's rules; the other systems have nothing of the kind.

/// How long the user may take over the question whether the app may record.
#[cfg(target_os = "ios")]
const ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(60);

/// Asks for a session that plays and records beside the sound of other apps,
/// through the loudspeaker unless something is plugged in. Asking again while
/// it is still that session leaves it alone: setting it anew makes the system
/// report a change of route to every stream that runs.
#[cfg(target_os = "ios")]
pub fn open() {
    use objc2_avf_audio::{
        AVAudioSession, AVAudioSessionCategoryOptions, AVAudioSessionCategoryPlayAndRecord,
    };

    // SAFETY: the shared session is there for as long as the app runs, and
    // may be asked for from every thread.
    let session = unsafe { AVAudioSession::sharedInstance() };
    // SAFETY: a constant of the system's library, which is linked.
    let Some(category) = (unsafe { AVAudioSessionCategoryPlayAndRecord }) else {
        return;
    };
    let options = AVAudioSessionCategoryOptions::MixWithOthers
        | AVAudioSessionCategoryOptions::DefaultToSpeaker
        | AVAudioSessionCategoryOptions::AllowBluetoothHFP;
    // SAFETY: only reads a property of the session.
    let now = unsafe { session.category() };
    // SAFETY: only reads a property of the session.
    let with = unsafe { session.categoryOptions() };
    let set = if &*now == category && with == options {
        Ok(())
    } else {
        // SAFETY: a category of the system with options that belong to it.
        unsafe { session.setCategory_withOptions_error(category, options) }
    };
    // SAFETY: takes no pointers of ours.
    let set = set.and_then(|()| unsafe { session.setActive_error(true) });
    if let Err(err) = set {
        tracing::warn!(code = err.code(), "the sound session did not open");
    }
}

/// See the iOS one: nothing to do elsewhere.
#[cfg(not(target_os = "ios"))]
pub fn open() {}

/// Whether the app may record. The first time the system asks the user, over
/// the app; this waits for the answer, a minute at most. A recording that
/// started before the answer would stay silent after it.
#[cfg(target_os = "ios")]
#[must_use]
#[expect(
    deprecated,
    reason = "its successor is not there before iOS 17, and the app starts on 15"
)]
pub fn may_record() -> bool {
    use std::sync::mpsc;

    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_avf_audio::AVAudioSession;

    let (tell, answer) = mpsc::channel();
    let answered = RcBlock::new(move |granted: Bool| {
        // Nobody listens any more once the minute is over.
        let _ = tell.send(granted.as_bool());
    });
    // SAFETY: the shared session is there for as long as the app runs, and
    // may be asked for from every thread.
    let session = unsafe { AVAudioSession::sharedInstance() };
    // SAFETY: the system keeps the block for as long as it needs it, and the
    // block may run on every thread: all it has is a channel's sender.
    unsafe { session.requestRecordPermission(&answered) };
    answer.recv_timeout(ANSWER_WITHIN).unwrap_or(false)
}

/// See the iOS one: elsewhere a recording that is not allowed does not open.
#[cfg(not(target_os = "ios"))]
#[must_use]
pub fn may_record() -> bool {
    true
}
