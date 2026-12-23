//! `ProfileActions` over `ClientHandle`.

use feat_chat::ChatActions;
use feat_profiles::ProfileActions;
use gpui::{App, Task};
use owncord_client::PrivacyError;
use owncord_services::Person;

use crate::chat::ClientChat;
use crate::settings::privacy_task;

impl ProfileActions for ClientChat {
    fn note(&self, person: Person, cx: &mut App) -> Task<Result<String, PrivacyError>> {
        let client = self.0.clone();
        privacy_task(
            cx,
            async move { client.note(person.session, person.user).await },
        )
    }

    fn set_note(
        &self,
        person: Person,
        text: String,
        cx: &mut App,
    ) -> Task<Result<String, PrivacyError>> {
        let client = self.0.clone();
        privacy_task(cx, async move {
            client.set_note(person.session, person.user, text).await
        })
    }

    fn set_blocked(
        &self,
        person: Person,
        blocked: bool,
        cx: &mut App,
    ) -> Task<Result<(), PrivacyError>> {
        let client = self.0.clone();
        privacy_task(cx, async move {
            if blocked {
                client.block(person.session, person.user).await
            } else {
                client.unblock(person.session, person.user).await
            }
        })
    }

    fn message(&self, person: Person, cx: &mut App) {
        self.open_dm(person.session, person.user, cx);
    }

    fn call(&self, person: Person, cx: &mut App) {
        self.call_person(person.session, person.user, cx);
    }

    fn developer_mode(&self) -> bool {
        ChatActions::developer_mode(self)
    }
}
