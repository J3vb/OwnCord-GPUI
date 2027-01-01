//! The sound session of the app on iOS. The system has one for the whole app:
//! it decides whether there is a microphone, which speaker plays and what
//! happens to the sound of other apps. Every stream holds the session for
//! what it is used for, and the last one gives it back. The other systems
//! have nothing of the kind.

use std::sync::{Mutex, PoisonError};

#[cfg(target_os = "ios")]
mod ios;
#[cfg(not(target_os = "ios"))]
mod other;

#[cfg(target_os = "ios")]
use ios as system;
#[cfg(not(target_os = "ios"))]
use other as system;

pub use system::{asking, may_record};

/// What a stream is for, the one that asks least of the phone first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SoundUse {
    /// The app's own short sounds: silent when the phone is set to silent.
    Notice,
    /// Sound the user started, such as a voice message.
    Listen,
    /// A call or a recording: the microphone, and the headset's call sound.
    Talk,
}

/// What the system has to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Open(SoundUse),
    GiveBack,
}

/// The streams that hold the session, and what it is set to.
#[derive(Debug)]
struct Session {
    holders: usize,
    set_to: Option<SoundUse>,
}

impl Session {
    const fn new() -> Self {
        Self {
            holders: 0,
            set_to: None,
        }
    }

    /// It only ever asks for more while somebody holds it: every change is a
    /// change of route to the streams that run. It is opened for every new
    /// holder, as the system may have ended it in between.
    fn take(&mut self, sound: SoundUse) -> Step {
        self.holders += 1;
        let most = self.set_to.map_or(sound, |now| now.max(sound));
        self.set_to = Some(most);
        Step::Open(most)
    }

    fn give_back(&mut self) -> Option<Step> {
        self.holders = self.holders.saturating_sub(1);
        if self.holders > 0 {
            return None;
        }
        self.set_to = None;
        Some(Step::GiveBack)
    }
}

static SESSION: Mutex<Session> = Mutex::new(Session::new());

/// The session is the app's for as long as this lives. Close the stream it is
/// for first.
#[derive(Debug)]
pub struct HeldSession(());

/// Opens the session for `sound`; call it before the stream is built.
#[must_use]
pub fn hold(sound: SoundUse) -> HeldSession {
    // Locked until the system is done, so that steps do not cross.
    let mut session = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
    system::run(session.take(sound));
    HeldSession(())
}

impl Drop for HeldSession {
    fn drop(&mut self) {
        let mut session = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(step) = session.give_back() {
            system::run(step);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_sound_does_not_ask_for_the_call_sound() {
        let mut session = Session::new();
        assert_eq!(session.take(SoundUse::Notice), Step::Open(SoundUse::Notice));
        assert_eq!(session.give_back(), Some(Step::GiveBack));
    }

    #[test]
    fn a_message_sound_in_a_call_leaves_the_call_as_it_is() {
        let mut session = Session::new();
        assert_eq!(session.take(SoundUse::Talk), Step::Open(SoundUse::Talk));
        assert_eq!(session.take(SoundUse::Notice), Step::Open(SoundUse::Talk));
        assert_eq!(session.give_back(), None);
        assert_eq!(session.give_back(), Some(Step::GiveBack));
    }

    #[test]
    fn a_call_that_starts_during_a_voice_message_gets_the_microphone() {
        let mut session = Session::new();
        session.take(SoundUse::Listen);
        assert_eq!(session.take(SoundUse::Talk), Step::Open(SoundUse::Talk));
    }

    #[test]
    fn after_a_call_the_next_sound_is_an_ordinary_one() {
        let mut session = Session::new();
        session.take(SoundUse::Talk);
        session.give_back();
        assert_eq!(session.take(SoundUse::Listen), Step::Open(SoundUse::Listen));
    }
}
