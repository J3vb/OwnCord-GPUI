//! `feat-chat` (L5): the option-D server shell (D-27, section 10.1): top
//! bar, channel tree with voice participants, voice panel slot, the message
//! list (`owncord_ui::MessageList`) with history paging, composer, member list, user bar, DM tabs
//! and the Direct button.
//!
//! Never: imports another feature; holds business rules (they live in
//! `owncord-core` and `owncord-client`).

pub mod actions;
pub mod views;

use std::rc::Rc;

use gpui::{App, AppContext as _, Entity};
use owncord_client::types::{ChannelId, SessionId, WindowKey};
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{RouteKind, ViewModels};

pub use views::shell::ServerShell;

/// What the shell asks of the client. The app implements it over
/// `ClientHandle`; tests over fakes.
pub trait ChatActions: 'static {
    /// Sends `text` to `channel` (a local echo appears through the deltas).
    fn send_message(&self, session: SessionId, channel: ChannelId, text: String, cx: &mut App);

    /// Reads one page of older history into `window` (the reader nears its
    /// oldest row).
    fn load_older(&self, session: SessionId, window: WindowKey, cx: &mut App);

    /// Reads one page of newer history into a `window` detached from the
    /// live tail.
    fn load_newer(&self, session: SessionId, window: WindowKey, cx: &mut App);

    /// The reader reached the live edge of `window`: loaded history may go.
    fn release_history(&self, session: SessionId, window: WindowKey, cx: &mut App);
}

/// Registers the server shell as the `Server` destination.
pub fn register(
    registry: &mut DestinationRegistry,
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    cx: &mut App,
) {
    actions::bind_keys(cx);
    registry.register(RouteKind::Server, move |window, cx| {
        let (models, chat) = (models.clone(), Rc::clone(&chat));
        cx.new(|cx| ServerShell::new(models, chat, window, cx))
            .into()
    });
}

// The bridge arrives in this crate with the typing and send-queue lanes.
use owncord_bridge as _;
