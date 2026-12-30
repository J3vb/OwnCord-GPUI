//! What a profile and a person's menu ask of the app.

use gpui::{App, Entity, Task, Window};
use owncord_client::PrivacyError;
use owncord_client::types::RoleId;
use owncord_services::Person;
use owncord_ui::{MenuItem, OverlayHost};

/// What a profile and a person's menu ask of the client.
pub trait ProfileActions: 'static {
    /// Reads the viewer's own note about `person`.
    fn note(&self, person: Person, cx: &mut App) -> Task<Result<String, PrivacyError>>;

    /// Saves `text` as that note and answers the stored one.
    fn set_note(
        &self,
        person: Person,
        text: String,
        cx: &mut App,
    ) -> Task<Result<String, PrivacyError>>;

    /// Blocks or unblocks `person`.
    fn set_blocked(
        &self,
        person: Person,
        blocked: bool,
        cx: &mut App,
    ) -> Task<Result<(), PrivacyError>>;

    /// Opens the direct message with `person`. A refusal tells the user.
    fn message(&self, person: Person, cx: &mut App);

    /// Opens the direct message with `person` and calls them there.
    fn call(&self, person: Person, cx: &mut App);

    /// What the viewer may do about `person` as a moderator; the windows
    /// open on `overlay`.
    fn moderate(&self, person: Person, overlay: &Entity<OverlayHost>, cx: &App) -> Vec<MenuItem>;

    /// Opens the window that reports `person` on `overlay`.
    fn report(
        &self,
        person: Person,
        overlay: &Entity<OverlayHost>,
        window: &mut Window,
        cx: &mut App,
    );

    /// The roles the viewer may give `person` or take from them: each with
    /// whether they have it and the entry that changes that.
    fn roles(&self, person: Person, cx: &App) -> Vec<(RoleId, bool, MenuItem)>;

    /// Whether ids can be copied (Settings > Advanced).
    fn developer_mode(&self) -> bool;

    /// Brings the main window to the front.
    fn show_main_window(&self, cx: &mut App);
}
