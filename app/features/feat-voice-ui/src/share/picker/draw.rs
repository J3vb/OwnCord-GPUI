//! How the share picker is drawn: the list on the left, the picked source
//! large on the right, the choices and buttons below.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, ElementId, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, img, prelude::FluentBuilder as _, px, relative, size,
};
use owncord_client::types::ShareableScreen;
use owncord_ui::kit::{IconName, Toggle, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::voice::call_name;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};

use super::{LOW, NARROW, SharePicker, TABS, Tab, name};
use crate::share::{
    RATES, Segment, ShareChoice, modes, problem_text, qualities, rate_text, segments, words,
};

impl SharePicker {
    /// "to Lounge · 4 in call".
    fn room(&self, cx: &App) -> SharedString {
        let m = self.models.read(cx);
        Text::new(Key::ShareTo)
            .arg("channel", call_name(m.voice.read(cx)))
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
                .when(on, |d| d.child(crate::view::top_bar::in_use(cx)))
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
                    .children(below)
                    .with_bar_of(&self.scroll, Bar::List),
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

    fn choices(&self, low: bool, cx: &mut Context<Self>) -> gpui::Div {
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
            // On a choice the arrows are not for the tabs of the list.
            .on_key_down(|ev, _, cx| {
                if matches!(ev.keystroke.key.as_str(), "left" | "right") {
                    cx.stop_propagation();
                }
            })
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
                            .child(words(Key::ShareAllSound))
                            .child(
                                div().debug_selector(|| "share-sound".into()).child(
                                    Toggle::new("share-sound", choice.sound)
                                        .on_change(move |on, _, cx| sound(cx, &|c| c.sound = on)),
                                ),
                            ),
                    ),
            )
            .when(!low, |d| {
                let hint = if self.asks.is_some() {
                    Key::ShareAllSoundHint
                } else {
                    Key::ShareListedSoundHint
                };
                d.child(
                    div()
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(words(hint)),
                )
            })
    }

    fn footer(&self, low: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
                    .when(!changing && !low, |d| d.child(words(Key::ShareDefaults))),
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
        let choices = (!changing).then(|| self.choices(room.height < px(LOW), cx));
        let narrow = room.width < px(NARROW);
        let asks = self.asks.is_some();
        let body = if asks {
            div().child(
                div()
                    .id("share-how")
                    .debug_selector(|| "share-how".into())
                    .flex_1()
                    .min_w_0()
                    .max_h(room.height - px(120.))
                    .overflow_y_scroll()
                    .p(t.space.s4)
                    .flex()
                    .flex_col()
                    .gap(t.space.s3)
                    .child(
                        div()
                            .debug_selector(|| "share-windows-asks".into())
                            .text_size(t.text.sm)
                            .text_color(c.text_muted)
                            .child(words(Key::ShareWindowsAsks)),
                    )
                    .children(choices),
            )
        } else if narrow {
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
            .w(px(if asks { 560. } else { 800. }).min(room.width))
            .when(!asks, |d| d.h(px(600.).min(room.height)))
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
            .child(self.footer(room.height < px(LOW), cx))
    }
}
