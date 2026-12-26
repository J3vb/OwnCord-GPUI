//! People whose sound arrives and does not decrypt: the key is asked for
//! again, and the client is told when that does not help.

use owncord_voice_api::VoiceOutputKind;
use tokio::time::Instant;

use super::{EngineTask, Media};
use crate::e2ee::Input;

impl EngineTask {
    /// Looks for people who speak and are not heard.
    pub(super) async fn look_for_unheard(&mut self) {
        let Some(call) = &mut self.call else { return };
        let Media::Live {
            audio, restoring, ..
        } = &mut call.media
        else {
            return;
        };
        if restoring.is_some() {
            return;
        }
        let (speakers, machine, sounds) = (&call.speakers, &call.machine, &call.sounds);
        let secured = call.secured;
        let found = audio.unheard.look(Instant::now(), |user| {
            // What the user does not play may be what the media server hears,
            // and who is refused has a mark of their own.
            let expected = secured && !machine.refuses(user) && !sounds.unplayed(user);
            speakers.heard(user).map(|heard| heard && expected)
        });
        let owner = call.owner;
        if let Some(told) = found.told {
            if !told.is_empty() {
                tracing::warn!(target: "owncord_voice", people = told.len(), "sound arrives and does not decrypt");
            }
            self.emit(owner, VoiceOutputKind::NotDecrypted(told)).await;
        }
        if !found.ask.is_empty() {
            tracing::info!(target: "owncord_voice", people = found.ask.len(), "people speak without a sound: asking for the key again");
            self.feed(Input::NotDecrypted(found.ask)).await;
        }
    }
}
