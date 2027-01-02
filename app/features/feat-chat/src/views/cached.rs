//! Parts of the shell that are drawn again only when something they show
//! changed. GPUI draws every view of a window again whenever one of them
//! does, unless the view is cached; a cached one must hear of every change
//! itself (G-781), so each follows the shell and the view models: of both,
//! what it shows (D-565).

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, IntoElement, ParentElement as _,
    Pixels, Render, StyleRefinement, Styled as _, Subscription, ViewElement, WeakEntity, Window,
    div,
};
use owncord_ui::Theme;
use owncord_viewmodel::{Audience, ViewModels};

use super::buddies;
use super::direct::DirectDock;
use super::message_box::MessageBox;
use super::panels;
use super::shell::ServerShell;

type Draw = fn(&ServerShell, &mut Window, &mut Context<ServerShell>) -> AnyElement;

/// What a part shows of the shell, as one value.
type Shows<M> = fn(&ServerShell, &App) -> M;

/// Draws `view` again whenever something changed that `part` shows of the
/// models, or that `shows` tells of the shell, while the subscriptions live.
pub(crate) fn follow<M: PartialEq + 'static>(
    (models, part): (&Entity<ViewModels>, Audience),
    (shell, shows): (&Entity<ServerShell>, Shows<M>),
    view: EntityId,
    cx: &mut App,
) -> Vec<Subscription> {
    let mut subs = ViewModels::follow(models, part, view, cx);
    subs.push(follow_shell(shell, view, shows, cx));
    subs
}

/// [`follow`] for the list of a conversation.
pub(crate) fn follow_messages(
    models: &Entity<ViewModels>,
    shell: &Entity<ServerShell>,
    list: EntityId,
    cx: &mut App,
) -> Vec<Subscription> {
    let shows = ServerShell::messages_show;
    follow((models, Audience::Messages), (shell, shows), list, cx)
}

/// Draws `list` again when the box under it answers another message, which
/// is marked there. The shell hears of its own box alone.
pub(crate) fn follow_reply(
    message_box: &Entity<MessageBox>,
    list: EntityId,
    cx: &mut App,
) -> Subscription {
    let answered = |b: &MessageBox| b.replying().map(|r| r.message);
    let mut last = answered(message_box.read(cx));
    cx.observe(message_box, move |b, cx| {
        let now = answered(b.read(cx));
        if now != last {
            last = now;
            cx.notify(list);
        }
    })
}

/// Draws `view` again when the shell changed and `shows` answers something
/// else than the last time. The first change always counts: the shell cannot
/// be asked here, it is often what makes the view.
fn follow_shell<M: PartialEq + 'static>(
    shell: &Entity<ServerShell>,
    view: EntityId,
    shows: Shows<M>,
    cx: &mut App,
) -> Subscription {
    let mut last = None;
    cx.observe(shell, move |shell, cx| {
        let now = Some(shows(shell.read(cx), cx));
        if now != last {
            last = now;
            cx.notify(view);
        }
    })
}

/// A column of the shell, drawn by `draw`.
pub(crate) struct CachedColumn {
    shell: WeakEntity<ServerShell>,
    draw: Draw,
    /// Times drawn (tests).
    draws: u64,
    _subscriptions: Vec<Subscription>,
}

impl CachedColumn {
    /// The left sidebar.
    pub(crate) fn sidebar(
        models: &Entity<ViewModels>,
        dock: &Entity<DirectDock>,
        cx: &mut Context<ServerShell>,
    ) -> Entity<Self> {
        let draw: Draw = |shell, window, cx| panels::sidebar(shell, window, cx).into_any_element();
        let shows = ServerShell::sidebar_shows;
        if !Theme::of(cx).layout.touch {
            return Self::new((models, Audience::Sidebar), shows, draw, cx);
        }
        // A phone has the direct messages in it too, and draws it only while
        // it is open.
        let pane = Self::new((models, Audience::Everything), shows, draw, cx);
        pane.update(cx, |this, cx| {
            let sub = cx.observe(dock, |_, _, cx| cx.notify());
            this._subscriptions.push(sub);
        });
        pane
    }

    /// The right member list.
    pub(crate) fn members(
        models: &Entity<ViewModels>,
        cx: &mut Context<ServerShell>,
    ) -> Entity<Self> {
        let shows = ServerShell::members_show;
        Self::new((models, Audience::Members), shows, buddies::column, cx)
    }

    fn new<M: PartialEq + 'static>(
        models: (&Entity<ViewModels>, Audience),
        shows: Shows<M>,
        draw: Draw,
        cx: &mut Context<ServerShell>,
    ) -> Entity<Self> {
        let shell = cx.entity();
        cx.new(|cx| Self {
            shell: shell.downgrade(),
            draw,
            draws: 0,
            _subscriptions: follow(models, (&shell, shows), cx.entity_id(), cx),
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
