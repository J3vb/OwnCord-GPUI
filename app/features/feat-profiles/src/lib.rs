//! `feat-profiles` (L5): the profile card that opens beside a name
//! (`docs/design/UI-83.md`), the viewer's own note on it, and the menu of a
//! person.
//!
//! Every other screen opens both through `owncord_services::people` and does
//! not know this crate.
//!
//! Never: imports another feature; holds business rules (they live in
//! `owncord-viewmodel` and `owncord-client`).

mod actions;
pub mod card;
mod home;
mod layer;
pub mod menu;
pub mod note;

use std::rc::Rc;

use gpui::{App, AppContext as _, Entity};
use owncord_services::init_people;
use owncord_viewmodel::ViewModels;

pub use actions::ProfileActions;
use layer::Opener;
pub use layer::Profiles;

/// Starts the profiles and lets every screen open them. The view belongs
/// over the main window's content.
pub fn start(
    models: Entity<ViewModels>,
    actions: Rc<dyn ProfileActions>,
    cx: &mut App,
) -> Entity<Profiles> {
    let profiles = cx.new(|cx| Profiles::new(models, actions, cx));
    init_people(Rc::new(Opener(profiles.downgrade())), cx);
    profiles
}
