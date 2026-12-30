//! `ProfileActions` over `ClientHandle`.

use feat_chat::ChatActions;
use feat_profiles::ProfileActions;
use gpui::{App, Entity, Task, Window};
use owncord_client::PrivacyError;
use owncord_client::types::RoleId;
use owncord_services::Person;
use owncord_ui::{MenuItem, OverlayHost};

use crate::actions::chat::ClientChat;
use crate::actions::settings::privacy_task;

impl ProfileActions for ClientChat {
    fn note(&self, person: Person, cx: &mut App) -> Task<Result<String, PrivacyError>> {
        let client = self.client.clone();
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
        let client = self.client.clone();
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
        let client = self.client.clone();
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

    fn moderate(&self, person: Person, overlay: &Entity<OverlayHost>, cx: &App) -> Vec<MenuItem> {
        crate::actions::moderation::member_items(&self.client, &self.models, overlay, person, cx)
    }

    fn report(
        &self,
        person: Person,
        overlay: &Entity<OverlayHost>,
        window: &mut Window,
        cx: &mut App,
    ) {
        crate::actions::moderation::report_member(
            &self.client,
            &self.models,
            overlay,
            person,
            window,
            cx,
        );
    }

    fn roles(&self, person: Person, cx: &App) -> Vec<(RoleId, bool, MenuItem)> {
        crate::actions::moderation::role_items(&self.client, &self.models, person, cx)
    }

    fn developer_mode(&self) -> bool {
        ChatActions::developer_mode(self)
    }

    fn show_main_window(&self, cx: &mut App) {
        crate::window::main::bring_forward(cx);
    }
}
