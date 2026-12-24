//! What a user may send into a call.

/// What the media server takes from this user besides the microphone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShareRights {
    /// A camera.
    pub camera: bool,
    /// A shared screen.
    pub screen: bool,
    /// Music, or the sound of a shared screen.
    pub sound: bool,
}

impl Default for ShareRights {
    fn default() -> Self {
        Self {
            camera: true,
            screen: true,
            sound: true,
        }
    }
}
