//! The app's whole window over a chat that is a fake.

use std::rc::Rc;

use feat_chat::ChatActions;
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext, px, size};
use owncord_app::window::shell::AppShell;
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::ViewModels;

/// Opens it at 1280 x 720.
pub fn open(
    models: &Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    cx: &mut TestAppContext,
) -> VisualTestContext {
    let mut registry = DestinationRegistry::new();
    cx.update(|cx| feat_chat::register(&mut registry, models.clone(), chat, None, cx));
    let (m, registry) = (models.clone(), Rc::new(registry));
    let (_, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| AppShell::new(m, registry, w, cx))
        });
    vcx.run_until_parked();
    vcx
}
