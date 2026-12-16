//! The destination registry (section 10.2): features register the view of
//! each route kind they own at start; the shell asks the registry and never
//! names a feature.

use gpui::{AnyView, App, Window};
use owncord_viewmodel::RouteKind;

/// Builds a destination's view (once per window; the shell keeps it).
pub type BuildView = Box<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// Route kinds and the views that render them.
#[derive(Default)]
pub struct DestinationRegistry {
    entries: Vec<(RouteKind, BuildView)>,
}

impl std::fmt::Debug for DestinationRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kinds: Vec<_> = self.entries.iter().map(|(k, _)| k).collect();
        f.debug_struct("DestinationRegistry")
            .field("kinds", &kinds)
            .finish()
    }
}

impl DestinationRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers the view of `kind`. One feature owns a kind: a second
    /// registration replaces the first and returns `false`.
    pub fn register(
        &mut self,
        kind: RouteKind,
        build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> bool {
        let fresh = !self.entries.iter().any(|(k, _)| *k == kind);
        self.entries.retain(|(k, _)| *k != kind);
        self.entries.push((kind, Box::new(build)));
        fresh
    }

    /// Whether `kind` has a view.
    pub fn has(&self, kind: RouteKind) -> bool {
        self.entries.iter().any(|(k, _)| *k == kind)
    }

    /// Builds the view of `kind`.
    pub fn build(&self, kind: RouteKind, window: &mut Window, cx: &mut App) -> Option<AnyView> {
        self.entries
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, b)| b(window, cx))
    }
}
