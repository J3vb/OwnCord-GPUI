//! The share picker (UI-156): the screens and windows with small pictures on
//! the left, the picked one large on the right, how to send it below.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ObjectFit, ParentElement as _, Render, RenderImage, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Task, WeakEntity,
    Window, div, img, prelude::FluentBuilder as _, px, relative, size,
};
use owncord_client::types::{PictureSize, ScreenShareProblem, ScreenSource, ShareableScreen};
use owncord_ui::kit::{IconName, Toggle, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};
use owncord_viewmodel::ViewModels;

use super::{
    RATES, ScreenShares, Segment, ShareChoice, modes, problem_text, qualities, rate_text, segments,
    words,
};
use crate::CallActions;
use crate::focus::Back;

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
/// Narrower than this the sources are above how to send them, without the
/// large picture.
const NARROW: f32 = 600.;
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

    /// Keeps the list and the pictures fresh for as long as the picker can be
    /// seen; where the user sees that pictures are taken, one of each is
    /// enough.
    fn look(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.sources, Some(Ok(_))) {
            return;
        }
        let once = self.actions.previews_show();
        self.looking = Some(cx.spawn(async move |this, cx| {
            let mut seen = HashSet::new();
            loop {
                let small = this.update(cx, |p, cx| {
                    let mut now: Vec<_> = p.all().iter().map(|s| s.source).collect();
                    now.retain(|s| seen.insert(*s) || !once);
                    (!now.is_empty()).then(|| p.take(now, SMALL, |p| &mut p.small, cx))
                });
                match small {
                    Ok(Some(small)) => small.await,
                    Ok(None) => {}
                    Err(_) => return,
                }
                cx.background_executor().timer(FRESH).await;
                // Behind something, or in a window that is not shown.
                while let Ok(false) = this.read_with(cx, |p, _| p.drawn.get() && !p.hidden) {
                    cx.background_executor().timer(FRESH).await;
                }
                let Ok(read) = this.update(cx, |p, cx| p.actions.shareable_screens(cx)) else {
                    return;
                };
                let sources = read.await;
                let large = this.update(cx, |p, cx| {
                    if let Ok(sources) = sources {
                        p.listed_again(sources, cx);
                    }
                    let picked = p.picked().filter(|_| !once)?.source;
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

    /// The sources a moment later: each keeps its place in the list under the
    /// pointer, new ones come last. When the picked one is gone, nothing is
    /// picked until the user picks again.
    fn listed_again(&mut self, mut now: Vec<ShareableScreen>, cx: &mut Context<Self>) {
        let before: Vec<_> = self.all().iter().map(|s| s.source).collect();
        now.sort_by_key(|s| {
            before
                .iter()
                .position(|b| *b == s.source)
                .unwrap_or(usize::MAX)
        });
        for gone in before
            .iter()
            .filter(|b| now.iter().all(|s| s.source != **b))
        {
            let images = [self.small.remove(gone), self.large.remove(gone)];
            for image in images.into_iter().flatten() {
                cx.drop_image(image, None);
            }
        }
        self.sources = Some(Ok(now));
        self.drawn.set(false);
        cx.notify();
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

    /// "to Lounge · 4 in the room".
    fn room(&self, cx: &App) -> SharedString {
        let m = self.models.read(cx);
        let channel = m.voice.read(cx).channel_name();
        Text::new(Key::ShareTo)
            .arg("channel", channel.as_deref().unwrap_or_default().to_owned())
            .arg("count", m.call_grid.read(cx).people().len().to_string())
            .resolve()
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        div()
            .flex_none()
            .px(t.space.s4)
            .py(t.space.s3)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .border_b_1()
            .border_color(c.border)
            .child(
                div()
                    .flex_1()
                    .text_size(t.text.md)
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(words(Key::ShareTitle)),
            )
            .child(
                div()
                    .debug_selector(|| "share-room".into())
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(icon(IconName::Volume2).size(px(14.)))
                    .child(div().min_w_0().truncate().child(self.room(cx))),
            )
            .child(
                div().debug_selector(|| "share-close".into()).child(
                    Button::icon("share-close", IconName::X, Text::new(Key::Cancel))
                        .small()
                        .on_click(self.does(Self::close, cx)),
                ),
            )
    }

    fn tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let cells = TABS.map(|tab| {
            let on = tab == self.tab;
            let (id, key) = match tab {
                Tab::Screens => ("share-tab-screens", Key::ShareScreens),
                Tab::Windows => ("share-tab-windows", Key::ShareWindows),
            };
            let label = Text::new(key)
                .arg("count", self.in_tab(tab).count().to_string())
                .resolve();
            owncord_ui::pressable(div().id(id), cx)
                .debug_selector(move || id.into())
                .relative()
                .px(t.space.s3)
                .py(px(9.))
                .cursor_pointer()
                .text_size(t.text.sm)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(if on { c.header_primary } else { c.text_muted })
                .hover(move |s| s.text_color(c.header_primary))
                .child(label)
                .when(on, |d| d.child(crate::bar::in_use(cx)))
                .on_click(cx.listener(move |this, _, _, cx| this.show_tab(tab, cx)))
        });
        div()
            .flex_none()
            .flex()
            .border_b_1()
            .border_color(c.border)
            .children(cells)
    }

    fn row(&self, at: usize, source: &ShareableScreen, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = source.source;
        let on = self.picks.get(&self.tab) == Some(&id);
        owncord_ui::pressable(div().id(ElementId::from(("share-source", at))), cx)
            .debug_selector(move || format!("share-source-{at}"))
            .flex_none()
            .p(px(7.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.sm)
            .border_l_2()
            .border_color(if on {
                c.accent
            } else {
                gpui::transparent_black()
            })
            .when(on, |d| d.bg(c.bg_active))
            .hover(move |s| s.bg(c.bg_active))
            .cursor_pointer()
            .child(
                div()
                    .flex_none()
                    .w(px(88.))
                    .h(px(50.))
                    .rounded(t.radius.sm)
                    .overflow_hidden()
                    .bg(c.bg_tertiary)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(c.text_muted)
                    .map(|d| match self.small.get(&id) {
                        Some(image) => d.child(
                            img(Arc::clone(image))
                                .size_full()
                                .object_fit(ObjectFit::Contain)
                                .rounded(t.radius.sm),
                        ),
                        None => d.child(icon(IconName::Monitor).size(px(18.))),
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(t.text.sm)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c.text_normal)
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(name(source)),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.pick(id, cx)))
            .into_any_element()
    }

    /// Why the list is empty, or that it comes.
    fn empty(&self) -> Option<SharedString> {
        match &self.sources {
            None => Some(words(Key::ShareLooking)),
            Some(Err(problem)) => Some(problem_text(*problem).resolve()),
            Some(Ok(_)) if self.in_tab(self.tab).next().is_none() => Some(words(Key::ShareNone)),
            Some(Ok(_)) => None,
        }
    }

    /// The tabs with the sources; in a narrow window `below` scrolls with
    /// them.
    fn list(&self, narrow: bool, below: Option<AnyElement>, cx: &mut Context<Self>) -> gpui::Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let sources: Vec<_> = self.in_tab(self.tab).cloned().collect();
        let rows: Vec<_> = (sources.iter().enumerate())
            .map(|(at, source)| self.row(at, source, cx))
            .collect();
        div()
            .h_full()
            .flex()
            .flex_col()
            .map(|d| match narrow {
                true => d.flex_1().min_w_0(),
                false => d.flex_none().w(px(250.)).border_r_1(),
            })
            .border_color(c.border)
            .child(self.tabs(cx))
            .child(
                div()
                    .id("share-sources")
                    .debug_selector(|| "share-sources".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p(t.space.s2)
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(self.empty().map(|line| {
                        div()
                            .debug_selector(|| "share-empty".into())
                            .p(t.space.s2)
                            .text_size(t.text.sm)
                            .text_color(c.text_muted)
                            .child(line)
                    }))
                    .children(rows)
                    .children(below),
            )
    }

    /// The picked source, large. The small picture stands in until it comes.
    fn large(&self, cx: &App) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let picked = self.picked();
        let image =
            picked.and_then(|s| (self.large.get(&s.source)).or_else(|| self.small.get(&s.source)));
        div()
            .debug_selector(|| "share-large".into())
            .flex_1()
            .min_h(px(120.))
            .rounded(t.radius.md)
            .overflow_hidden()
            .bg(c.bg_tertiary)
            .flex()
            .items_center()
            .justify_center()
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .map(|d| match image {
                Some(image) => d.child(
                    img(Arc::clone(image))
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .rounded(t.radius.md),
                ),
                // A minimised window, or one that Windows does not show.
                None if picked.is_some() => d.child(words(Key::ShareNoPicture)),
                None => d,
            })
    }

    fn choices(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let choice = self.choice;
        let me = cx.entity().downgrade();
        let set = move |cx: &mut App, f: &dyn Fn(&mut ShareChoice)| {
            me.update(cx, |p, cx| {
                f(&mut p.choice);
                cx.notify();
            })
            .ok();
        };
        let (mode, quality, rate, sound) = (set.clone(), set.clone(), set.clone(), set);
        let rates = RATES
            .map(|fps| Segment {
                value: fps,
                name: rate_text(choice.rate(fps)),
                note: None,
            })
            .into();
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(t.space.s2)
            .child(segments(
                "share-mode",
                modes(true),
                choice.mode,
                move |value, cx| mode(cx, &|c| *c = c.with_mode(value)),
                cx,
            ))
            .child(segments(
                "share-quality",
                qualities(choice, true),
                choice.quality,
                move |value, cx| quality(cx, &|c| c.quality = value),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s4)
                    .child(
                        segments(
                            "share-fps",
                            rates,
                            choice.fps,
                            move |value, cx| rate(cx, &|c| c.fps = value),
                            cx,
                        )
                        .w(relative(0.5)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(t.text.sm)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(words(Key::ShareItsSound))
                            .child(
                                div().debug_selector(|| "share-sound".into()).child(
                                    Toggle::new("share-sound", choice.sound)
                                        .on_change(move |on, _, cx| sound(cx, &|c| c.sound = on)),
                                ),
                            ),
                    ),
            )
    }

    fn footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let changing = self.instead.is_some();
        let confirm = if changing {
            Key::ShareSwitch
        } else {
            Key::ShareGoLive
        };
        div()
            .flex_none()
            .px(t.space.s4)
            .py(t.space.s3)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .border_t_1()
            .border_color(c.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .when(!changing, |d| d.child(words(Key::ShareDefaults))),
            )
            .child(
                div().debug_selector(|| "share-cancel".into()).child(
                    Button::new(
                        "share-cancel",
                        ButtonKind::Secondary,
                        Text::new(Key::Cancel),
                    )
                    .on_click(self.does(Self::close, cx)),
                ),
            )
            .child(
                div().debug_selector(|| "share-go".into()).child(
                    Button::new("share-go", ButtonKind::Primary, Text::new(confirm))
                        .leading_icon(IconName::Monitor)
                        .disabled(!self.ready(cx))
                        .on_click(self.does(Self::confirm, cx)),
                ),
            )
    }
}

impl Render for SharePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn.set(true);
        let t = *Theme::of(cx);
        let c = t.colors;
        let room = window.viewport_size() - size(px(32.), px(32.));
        let changing = self.instead.is_some();
        let choices = (!changing).then(|| self.choices(cx));
        let narrow = room.width < px(NARROW);
        let body = if narrow {
            let below = choices.map(|d| d.flex_none().mt(t.space.s2).into_any_element());
            div().child(self.list(true, below, cx))
        } else {
            div().child(self.list(false, None, cx)).child(
                div()
                    .id("share-how")
                    .debug_selector(|| "share-how".into())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .p(t.space.s4)
                    .flex()
                    .flex_col()
                    .gap(t.space.s2)
                    .child(self.large(cx))
                    .children(choices),
            )
        };
        div()
            .id("share-picker")
            .debug_selector(|| "share-picker".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close(cx)))
            .w(px(800.).min(room.width))
            .h(px(600.).min(room.height))
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .overflow_hidden()
            .bg(c.bg_primary)
            .border_1()
            .border_color(c.border_strong)
            .shadow_lg()
            .child(self.header(cx))
            .child(body.flex_1().min_h_0().flex())
            .child(self.footer(cx))
    }
}
