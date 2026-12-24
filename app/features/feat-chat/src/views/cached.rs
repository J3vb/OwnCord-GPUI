//! Parts of the shell that are drawn again only when something they show
//! changed. GPUI draws every view of a window again whenever one of them
//! does, unless the view is cached; a cached one must hear of every change
//! itself, so each listens to the shell and to all the view models (G-781).

use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels, Render,
    StyleRefinement, Styled as _, Subscription, ViewElement, WeakEntity, Window, div,
};
use owncord_viewmodel::ViewModels;

use super::shell::ServerShell;

type Draw = fn(&ServerShell, &mut Window, &mut Context<ServerShell>) -> AnyElement;

/// A column of the shell, drawn by `draw`.
pub(crate) struct CachedColumn {
    shell: WeakEntity<ServerShell>,
    draw: Draw,
    /// Times drawn (tests).
    draws: u64,
    _subscriptions: Vec<Subscription>,
}

impl CachedColumn {
    pub(crate) fn new(
        models: &Entity<ViewModels>,
        draw: Draw,
        cx: &mut Context<ServerShell>,
    ) -> Entity<Self> {
        let shell = cx.entity();
        cx.new(|cx| {
            let mut subs = ViewModels::observe_all(models, cx, |_: &mut Self, cx| cx.notify());
            subs.push(cx.observe(&shell, |_, _, cx| cx.notify()));
            Self {
                shell: shell.downgrade(),
                draw,
                draws: 0,
                _subscriptions: subs,
            }
        })
    }

    pub(crate) fn draws(&self) -> u64 {
        self.draws
    }

    /// The pane as a column `width` wide, as high as its row.
    pub(crate) fn column(pane: &Entity<Self>, width: Pixels) -> ViewElement<Entity<Self>> {
        let mut style = StyleRefinement::default().w(width).flex_none();
        style.min_size.height = Some(Pixels::ZERO.into());
        pane.clone().cached(style)
    }
}

impl Render for CachedColumn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.draws += 1;
        let draw = self.draw;
        let content = (self.shell)
            .update(cx, |shell, cx| draw(shell, window, cx))
            .ok();
        div().size_full().flex().children(content)
    }
}
