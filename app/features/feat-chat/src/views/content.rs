//! What stands in the main pane in place of a chat: the view of another
//! feature, for a channel that is no conversation or for a page of the
//! server. No chat is open then: there is no message box and no draft, and
//! no messages are read. The thread column beside it works as always.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyView, App, Context, Entity, Window};
use owncord_client::types::ChannelId;
use owncord_ui::OverlayHost;
use owncord_viewmodel::MainContent;

use super::shell::ServerShell;

/// Builds a view for the main pane. Its dialogs go on the shell's overlay.
pub type BuildContent = Rc<dyn Fn(&Entity<OverlayHost>, &mut Window, &mut App) -> AnyView>;

/// The views other features draw in place of the chat, one for each kind of
/// content. Each is built when it first shows and then kept, so it follows
/// the navigator for what to show.
#[derive(Clone, Default)]
pub struct ContentParts(HashMap<MainContent, BuildContent>);

impl ContentParts {
    /// Shows `content` with `view`.
    #[must_use]
    pub fn with(mut self, content: MainContent, view: BuildContent) -> Self {
        self.0.insert(content, view);
        self
    }
}

/// The parts of one shell and the views built from them.
#[derive(Default)]
pub(crate) struct ContentSlots {
    parts: ContentParts,
    views: HashMap<MainContent, AnyView>,
}

impl ServerShell {
    /// Shows `parts` in place of the chat.
    #[must_use]
    pub fn with_content(
        mut self,
        parts: ContentParts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        self.set_content(parts, window, cx);
        self
    }

    /// As [`Self::with_content`], on a shell that is open.
    pub fn set_content(
        &mut self,
        parts: ContentParts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.contents = ContentSlots {
            parts,
            views: HashMap::new(),
        };
        self.sync(window, cx);
    }

    /// What stands in place of the chat now. Content nobody draws is none:
    /// its channel opens as a chat. The question before an age-restricted
    /// channel comes first.
    pub fn content(&self, cx: &App) -> Option<MainContent> {
        if self.asks_age() {
            return None;
        }
        let content = self.models.read(cx).main_content(cx)?;
        (self.contents.parts.0.contains_key(&content)).then_some(content)
    }

    /// The view of [`Self::content`].
    pub(crate) fn content_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        let content = self.content(cx)?;
        if let Some(view) = self.contents.views.get(&content) {
            return Some(view.clone());
        }
        let build = self.contents.parts.0.get(&content)?.clone();
        let view = build(&self.overlay, window, cx);
        self.contents.views.insert(content, view.clone());
        Some(view)
    }

    /// The main pane's channel, open as a chat or not.
    pub(crate) fn shown_channel(&self, cx: &App) -> Option<ChannelId> {
        self.models.read(cx).navigator.read(cx).main_channel()
    }
}
