//! The share picker (UI-156): what it lists, which source is picked, and the
//! pictures it takes of them.

mod draw;

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Context, Entity, FocusHandle, KeyDownEvent, RenderImage, ScrollHandle, SharedString,
    Subscription, Task, WeakEntity, Window,
};
use owncord_client::types::{PictureSize, ScreenShareProblem, ScreenSource, ShareableScreen};
use owncord_ui::{Key, Text, UserText};
use owncord_viewmodel::ViewModels;

use super::{ScreenShares, ShareChoice};
use crate::actions::CallActions;
use crate::view::focus::Back;

/// The least size of the pictures in the list, in pixels.
const SMALL: PictureSize = PictureSize {
    width: 200,
    height: 120,
};
/// And of the large one.
const LARGE: PictureSize = PictureSize {
    width: 760,
    height: 430,
};
/// How long the pictures stay before they are taken again.
const FRESH: Duration = Duration::from_secs(2);
/// How long a source stays picked before its large picture is taken: with a
/// key held down the list runs past many.
const SETTLED: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Tab {
    Screens,
    Windows,
}

const TABS: [Tab; 2] = [Tab::Screens, Tab::Windows];

impl Tab {
    fn of(source: ScreenSource) -> Self {
        match source {
            ScreenSource::Screen { .. } => Self::Screens,
            _ => Self::Windows,
        }
    }
}

/// What the user reads for a source.
fn name(source: &ShareableScreen) -> SharedString {
    match source.source {
        ScreenSource::Screen { .. } => Text::new(Key::ShareScreen)
            .arg("number", source.number.max(1).to_string())
            .resolve(),
        _ => UserText::new(source.title.to_string()).0,
    }
}

type Images = HashMap<ScreenSource, Arc<RenderImage>>;

/// The open picker.
pub struct SharePicker {
    models: Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    shares: WeakEntity<ScreenShares>,
    choice: ShareChoice,
    /// What is shared already: only another source is picked.
    instead: Option<ScreenSource>,
    /// `None` until the system answered.
    sources: Option<Result<Vec<ShareableScreen>, ScreenShareProblem>>,
    tab: Tab,
    /// The last one picked in each tab.
    picks: HashMap<Tab, ScreenSource>,
    small: Images,
    large: Images,
    /// Takes the pictures again and again.
    looking: Option<Task<()>>,
    /// Takes the large one of a source just picked.
    first_look: Option<Task<()>>,
    /// The picker was drawn since the last pictures: the user can see it.
    drawn: Cell<bool>,
    /// The window is minimised or covered.
    hidden: bool,
    /// What had the focus before.
    back: Option<Back>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl SharePicker {
    pub(super) fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        shares: WeakEntity<ScreenShares>,
        (choice, instead): (ShareChoice, Option<ScreenSource>),
        cx: &mut Context<Self>,
    ) -> Self {
        let voice = models.read(cx).voice.clone();
        let read = actions.shareable_screens(cx);
        cx.spawn(async move |this, cx| {
            let sources = read.await;
            this.update(cx, |p, cx| p.listed(sources, cx)).ok();
        })
        .detach();
        Self {
            _subscriptions: vec![
                cx.observe(&voice, |_, _, cx| cx.notify()),
                cx.on_release(move |this, cx| {
                    for image in this.small.drain().chain(this.large.drain()) {
                        cx.drop_image(image.1, None);
                    }
                    if let Some(back) = this.back.take() {
                        back.give(&this.focus, cx);
                    }
                }),
            ],
            models,
            actions,
            shares,
            choice,
            instead,
            sources: None,
            tab: Tab::Screens,
            picks: HashMap::new(),
            small: Images::new(),
            large: Images::new(),
            looking: None,
            first_look: None,
            drawn: Cell::new(true),
            hidden: false,
            back: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    /// Takes the focus; `back` is what had it before the card that this one
    /// takes the place of.
    pub(super) fn open(&mut self, back: Option<Back>, window: &mut Window, cx: &mut Context<Self>) {
        let seen = cx.observe_window_visibility(window, |this, _, window, cx| {
            this.hidden = !window.is_visible();
            cx.notify();
        });
        self._subscriptions.push(seen);
        self.back = Some(match back {
            Some(back) => back.hand_on(&self.focus, window, cx),
            None => Back::take(&self.focus, window, cx),
        });
    }

    pub(super) fn keys(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn all(&self) -> &[ShareableScreen] {
        match &self.sources {
            Some(Ok(sources)) => sources,
            _ => &[],
        }
    }

    fn in_tab(&self, tab: Tab) -> impl Iterator<Item = &ShareableScreen> {
        self.all().iter().filter(move |s| Tab::of(s.source) == tab)
    }

    /// The source picked in the tab that shows.
    fn picked(&self) -> Option<&ShareableScreen> {
        let pick = self.picks.get(&self.tab)?;
        self.all().iter().find(|s| s.source == *pick)
    }

    fn listed(
        &mut self,
        sources: Result<Vec<ShareableScreen>, ScreenShareProblem>,
        cx: &mut Context<Self>,
    ) {
        self.sources = Some(sources);
        let shared = self
            .instead
            .filter(|s| self.all().iter().any(|a| a.source == *s));
        if let Some(source) = shared {
            self.picks.insert(Tab::of(source), source);
        }
        let tab = match shared {
            Some(source) => Tab::of(source),
            None if self.in_tab(Tab::Screens).next().is_some() => Tab::Screens,
            None => Tab::Windows,
        };
        self.show_tab(tab, cx);
        self.look(cx);
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.scroll.set_offset(gpui::Point::default());
        let first = self.in_tab(tab).next().map(|s| s.source);
        if let Some(source) = self.picks.get(&tab).copied().or(first) {
            self.pick(source, cx);
        }
        cx.notify();
    }

    fn pick(&mut self, source: ScreenSource, cx: &mut Context<Self>) {
        self.picks.insert(self.tab, source);
        let at = self.in_tab(self.tab).position(|s| s.source == source);
        if let Some(at) = at {
            self.scroll.scroll_to_item(at);
        }
        self.first_look = (!self.large.contains_key(&source)).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SETTLED).await;
                let look = |p: &mut Self, cx: &mut Context<Self>| {
                    p.take(vec![source], LARGE, |p| &mut p.large, cx)
                };
                if let Ok(large) = this.update(cx, look) {
                    large.await;
                }
            })
        });
        cx.notify();
    }

    /// Takes pictures of `sources` into `to`, as they come.
    fn take(
        &self,
        sources: Vec<ScreenSource>,
        at_least: PictureSize,
        to: fn(&mut Self) -> &mut Images,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let me = cx.entity().downgrade();
        let each = move |source, image, cx: &mut App| {
            me.update(cx, |p, cx| {
                if let Some(old) = to(p).insert(source, image) {
                    cx.drop_image(old, None);
                }
                p.drawn.set(false);
                cx.notify();
            })
            .ok();
        };
        self.actions
            .screen_previews(sources, at_least, Box::new(each), cx)
    }

    /// Keeps the pictures fresh for as long as the picker can be seen; where
    /// the user sees that they are taken, once is enough.
    fn look(&mut self, cx: &mut Context<Self>) {
        let all: Vec<_> = self.all().iter().map(|s| s.source).collect();
        if all.is_empty() {
            return;
        }
        let once = self.actions.previews_show();
        self.looking = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(small) =
                    this.update(cx, |p, cx| p.take(all.clone(), SMALL, |p| &mut p.small, cx))
                else {
                    return;
                };
                small.await;
                if once {
                    return;
                }
                cx.background_executor().timer(FRESH).await;
                // Behind something, or in a window that is not shown.
                while let Ok(false) = this.read_with(cx, |p, _| p.drawn.get() && !p.hidden) {
                    cx.background_executor().timer(FRESH).await;
                }
                let large = this.update(cx, |p, cx| {
                    let picked = p.picked()?.source;
                    Some(p.take(vec![picked], LARGE, |p| &mut p.large, cx))
                });
                match large {
                    Ok(Some(large)) => large.await,
                    Ok(None) => {}
                    Err(_) => return,
                }
            }
        }));
    }

    /// Whether what is picked can be shared.
    fn ready(&self, cx: &App) -> bool {
        self.picked().is_some() && self.models.read(cx).voice.read(cx).held()
    }

    /// A button's handler.
    fn does(
        &self,
        f: fn(&mut Self, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> impl Fn(&mut Window, &mut App) + use<> {
        let me = cx.entity().downgrade();
        move |_, cx| {
            me.update(cx, f).ok();
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.shares.update(cx, ScreenShares::close_picker).ok();
    }

    /// "Go live".
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if !self.ready(cx) {
            return;
        }
        let Some((source, name)) = self.picked().map(|s| (s.source, name(s))) else {
            return;
        };
        let choice = self.choice;
        self.shares
            .update(cx, |s, cx| {
                s.close_picker(cx);
                s.share(source, name, choice, cx);
            })
            .ok();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let sources: Vec<_> = self.in_tab(self.tab).map(|s| s.source).collect();
        let now = self.picks.get(&self.tab);
        let at = sources.iter().position(|s| Some(s) == now).unwrap_or(0);
        let last = sources.len().saturating_sub(1);
        let to = match ev.keystroke.key.as_str() {
            "escape" => {
                self.close(cx);
                None
            }
            // On a button it presses that one.
            "enter" if self.focus.is_focused(window) => {
                self.confirm(cx);
                None
            }
            "left" | "right" => {
                let other = match self.tab {
                    Tab::Screens => Tab::Windows,
                    Tab::Windows => Tab::Screens,
                };
                self.show_tab(other, cx);
                None
            }
            "up" => Some(at.checked_sub(1).unwrap_or(last)),
            "down" => Some(if at == last { 0 } else { at + 1 }),
            "home" => Some(0),
            "end" => Some(last),
            _ => return,
        };
        if let Some(source) = to.and_then(|to| sources.get(to)) {
            self.pick(*source, cx);
        }
        cx.stop_propagation();
    }
}
