//! The sound session of the app on iOS. Until an app asks for a session that
//! records too, the system lists no microphone and plays its sound through
//! the earpiece's rules; the other systems have nothing of the kind.

/// Asks for a session that plays and records beside the sound of other apps,
/// through the loudspeaker unless something is plugged in. Asking again
/// changes nothing. The system asks the user for the microphone by itself,
/// once a recording starts.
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
    // SAFETY: a category of the system with options that belong to it.
    let set = unsafe { session.setCategory_withOptions_error(category, options) };
    // SAFETY: takes no pointers of ours.
    let set = set.and_then(|()| unsafe { session.setActive_error(true) });
    if let Err(err) = set {
        tracing::warn!(code = err.code(), "the sound session did not open");
    }
}

/// See the iOS one: nothing to do elsewhere.
#[cfg(not(target_os = "ios"))]
pub fn open() {}
