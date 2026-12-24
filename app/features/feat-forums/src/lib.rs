//! `feat-forums` (L5): a forum channel in the main pane (`docs/design/
//! UI-92.md`): its posts in four layouts, their order and tag filter, and
//! the forum's guidelines; New Post (`docs/design/UI-93.md`); and the
//! forum's settings (`docs/design/UI-94.md`). A post opens in
//! the shell's thread column.
//!
//! The server shell shows the view in place of the chat (D-330); it does
//! not know this crate.
//!
//! Never: imports another feature; holds business rules (they live in
//! `owncord-viewmodel`'s `ForumPages` and `owncord-client`).

mod actions;
mod bar;
mod choices;
mod foot;
mod names;
mod new_post;
mod post;
mod rows;
mod settings;
pub mod view;

use std::rc::Rc;

use gpui::{AnyView, App, AppContext as _, Entity, Window};
use owncord_ui::OverlayHost;
use owncord_viewmodel::ViewModels;

use choices::follow_choices;

pub use actions::ForumActions;
pub use new_post::NewPostDialog;
pub use settings::ForumSettingsView;
pub use view::ForumView;

/// Builds the view, once per window.
pub type Build = Rc<dyn Fn(&Entity<OverlayHost>, &mut Window, &mut App) -> AnyView>;

/// Follows the forum settings and returns the forum view for the main pane.
pub fn init(models: &Entity<ViewModels>, actions: Rc<dyn ForumActions>, cx: &mut App) -> Build {
    follow_choices(&actions.store(), models, cx);
    let models = models.clone();
    Rc::new(move |overlay, _, cx| {
        let (models, actions) = (models.clone(), Rc::clone(&actions));
        cx.new(|cx| ForumView::new(models, actions, overlay.downgrade(), cx))
            .into()
    })
}
