//! What the share button shows while a screen is shared (UI-157): what the
//! others see, how it is sent, another source, and Stop.
//!
//! Its look is that of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/voiceWidget/streamCard.ts` and
//! `Client/src/styles/app/voice-widget.css`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{
    ScreenShareState, ScreenSource, SoundShareState, VideoKind, VideoSource,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{ArrowInk, CardButton, Key, Theme, Toggle};
use owncord_viewmodel::ViewModels;

use super::{
    ScreenShares, ShareChoice, modes, qualities, rate_text, segments, sending, size_text,
    waits_for, words,
};
use crate::actions::CallActions;
use crate::view::focus::Back;
use crate::view::surface::{Surface, open_source};

const WIDTH: Pixels = px(360.);
/// The picture's height: 16:9 of what the card leaves it.
const PREVIEW: Pixels = px(186.);

/// The card.
pub struct ShareCard {
    models: Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    shares: WeakEntity<ScreenShares>,
    /// What the others see, unless it is hidden.
    picture: Option<(Entity<Surface>, Subscription)>,
    /// Where it ends in the window: it has the room above that.
    bottom: Rc<Cell<Option<Pixels>>>,
    /// It fills that room: without the arrow, as what scrolls has none.
    tight: Rc<Cell<bool>>,
    /// The button it is above.
    button: Entity<CardButton>,
    focus: FocusHandle,
    /// What had the focus before.
    back: Option<Back>,
    _subscriptions: Vec<Subscription>,
}

impl ShareCard {
    pub(super) fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        (shares, button): (WeakEntity<ScreenShares>, Entity<CardButton>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let voice = models.read(cx).voice.clone();
        let mut subs = vec![cx.observe(&voice, |_, _, cx| cx.notify())];
        if let Some(shares) = shares.upgrade() {
            subs.push(cx.observe(&shares, |_, _, cx| cx.notify()));
        }
        subs.push(cx.on_release(|this, cx| {
            if let Some(back) = this.back.take() {
                back.give(&this.focus, cx);
            }
        }));
        let focus = cx.focus_handle();
        let mut card = Self {
            models,
            actions,
            shares,
            picture: None,
            bottom: Rc::default(),
            tight: Rc::default(),
            button,
            back: Some(Back::take(&focus, window, cx)),
            focus,
            _subscriptions: subs,
        };
        card.show_picture(true, window, cx);
        card
    }

    /// Takes what had the focus, for what opens in the card's place.
    pub(super) fn back(&mut self) -> Option<Back> {
        self.back.take()
    }

    fn show_picture(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let grid = self.models.read(cx).call_grid.read(cx);
        let me = grid.people().iter().find(|p| p.me).map(|p| p.user);
        let session = grid.place().map(|p| p.0);
        self.picture = on
            .then_some(())
            .and(session)
            .zip(me)
            .map(|(session, user)| {
                let kind = VideoKind::Screen;
                let source = VideoSource { user, kind };
                let view = self.actions.videos().open(session, source);
                let own = (&self.actions, self.shares.clone());
                let surface = open_source(view, source, &self.models, own, window, cx);
                let corners = Theme::of(cx).radius.sm;
                surface.update(cx, |s, _| s.set_corners(corners));
                let changed = cx.observe(&surface, |_, _, cx| cx.notify());
                (surface, changed)
            });
        cx.notify();
    }

    fn with(&self, cx: &mut App, f: impl FnOnce(&mut ScreenShares, &mut Context<ScreenShares>)) {
        self.shares.update(cx, f).ok();
    }

    /// The picture with the button that hides it, or the one that brings it
    /// back.
    fn view(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let me = cx.entity().downgrade();
        let shown = self.picture.is_some();
        let label = if shown {
            Key::ShareHidePreview
        } else {
            Key::ShareShowPreview
        };
        let over = move || {
            div()
                .absolute()
                .px(px(7.))
                .py(px(3.))
                .rounded(t.radius.sm)
                .bg(gpui::black().opacity(0.7))
                .text_size(t.text.xxs)
                .text_color(gpui::white())
        };
        let button = owncord_ui::pressable(over().id("share-preview-toggle"), cx)
            .debug_selector(|| "share-preview-toggle".into())
            .top(px(6.))
            .right(px(6.))
            .hover(|s| s.bg(gpui::black()))
            .cursor_pointer()
            .child(words(label))
            .on_click(move |_, window, cx| {
                me.update(cx, |this, cx| this.show_picture(!shown, window, cx))
                    .ok();
            });
        let frame = div()
            .relative()
            .mt(px(10.))
            .w_full()
            .rounded(t.radius.sm)
            .overflow_hidden()
            .border_1()
            .border_color(c.border)
            .bg(c.bg_tertiary);
        let Some((surface, _)) = &self.picture else {
            return frame
                .flex_none()
                .h(px(34.))
                .child(button)
                .into_any_element();
        };
        let state = self.models.read(cx).voice.read(cx).screen();
        let waits = waits_for(state, surface.read(cx).has_picture());
        frame
            .debug_selector(|| "share-preview".into())
            .h(PREVIEW)
            // In a low window it gives way before the rest has to scroll.
            .min_h(px(96.))
            .child(surface.clone())
            .child(
                over()
                    .left(px(8.))
                    .bottom(px(8.))
                    .child(words(waits.unwrap_or(Key::ShareWhatOthersSee))),
            )
            .child(button)
            .into_any_element()
    }

    /// Another source, and Stop.
    fn buttons(&self, cx: &App) -> gpui::Div {
        let c = Theme::of(cx).colors;
        let (change, stop) = (self.shares.clone(), self.shares.clone());
        div()
            .flex_none()
            .mt(px(12.))
            .flex()
            .gap(px(8.))
            .child(
                button(("share-change", IconName::Monitor, px(15.)), c.bg_input, cx)
                    .border_color(c.border_strong)
                    .text_color(c.text_normal)
                    .hover(move |s| s.bg(c.bg_active))
                    .child(words(Key::ShareChange))
                    .on_click(move |_, window, cx| {
                        change.update(cx, |s, cx| s.pick(true, window, cx)).ok();
                    }),
            )
            .child(
                button(("share-stop", IconName::Square, px(13.)), c.danger_fill, cx)
                    .border_color(gpui::transparent_black())
                    .text_color(c.on_fill)
                    .hover(move |s| s.bg(c.danger_fill_hover))
                    .child(words(Key::ShareStop))
                    .on_click(move |_, _, cx| {
                        stop.update(cx, |s, cx| s.stop(cx)).ok();
                    }),
            )
    }
}

/// A button under the card, with its name in tests, its icon and the icon's
/// size.
fn button(
    (id, glyph, size): (&'static str, IconName, Pixels),
    fill: gpui::Hsla,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    owncord_ui::pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .flex_1()
        .min_w_0()
        .min_h(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(Theme::of(cx).radius.sm)
        .border_1()
        .bg(fill)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .cursor_pointer()
        .child(icon(glyph).size(size))
}

pub(crate) fn pill(text: SharedString, good: bool, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .px(t.space.s2)
        .py(px(3.))
        .rounded_full()
        .bg(c.bg_input)
        .border_1()
        .border_color(if good {
            c.text_positive.opacity(0.45)
        } else {
            c.border
        })
        .text_size(t.text.xxs)
        .text_color(if good { c.text_positive } else { c.text_normal })
        .child(text)
}

fn eyebrow(key: Key, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .flex_none()
        .text_size(t.text.xxs)
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(words(key).to_uppercase())
}

/// The name of a row of choices under it.
fn heading(key: Key, cx: &App) -> gpui::Div {
    eyebrow(key, cx).mt(px(12.)).mb(px(6.))
}

/// LIVE, a red pill with a white dot.
fn live_pill(cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .debug_selector(|| "share-card-live".into())
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(6.))
        .py(px(2.))
        .rounded(t.radius.sm)
        .bg(t.colors.danger_fill)
        .text_size(t.text.xxs)
        .font_weight(gpui::FontWeight::EXTRA_BOLD)
        .text_color(t.colors.on_fill)
        .child(div().size(px(6.)).rounded_full().bg(t.colors.on_fill))
        .child(words(Key::Live))
}

/// "You're sharing a window".
fn sharing(source: ScreenSource) -> SharedString {
    words(match source {
        ScreenSource::Screen { .. } => Key::ShareCardScreen,
        ScreenSource::Desktop { .. } => Key::ShareCardAny,
        _ => Key::ShareCardWindow,
    })
}

/// What the user shares, in words, and its name where that is known.
pub(crate) fn what_text(shares: &ScreenShares) -> (SharedString, SharedString) {
    match &shares.shared {
        Some(shared) => (sharing(shared.share.source), shared.name.clone()),
        None => (words(Key::ShareCardAny), SharedString::default()),
    }
}

/// Whether the sound goes along, in words, and whether it does.
pub(crate) fn sound_words(sound: SoundShareState) -> (SharedString, bool) {
    let key = match sound {
        SoundShareState::On => Key::ShareSoundOn,
        SoundShareState::Starting => Key::ShareSoundStarting,
        _ => Key::ShareSoundOff,
    };
    (words(key), sound == SoundShareState::On)
}

/// Whether the share is on its way or the desktop still asks what to share,
/// and under that what is shared.
fn title(source: ScreenSource, live: bool, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    let head = div()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .child(if live {
            live_pill(cx)
        } else {
            pill(words(Key::ShareStarting), false, cx)
                .debug_selector(|| "share-card-starting".into())
        })
        .child(eyebrow(Key::ShareHeading, cx));
    div()
        .debug_selector(|| "share-card-title".into())
        .flex_none()
        .child(head)
        .child(
            div()
                .mt(t.space.s2)
                .text_size(t.text.md)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(t.colors.header_primary)
                .child(sharing(source)),
        )
}

impl Render for ShareCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (me, bottom) = (cx.entity().downgrade(), Rc::clone(&self.bottom));
        let (tight, edge) = (Rc::clone(&self.tight), t.space.s2);
        let measured = move |bounds: Vec<Bounds<Pixels>>, _: &mut Window, cx: &mut App| {
            let now = bounds.first().map(Bounds::bottom);
            let fills = (bounds.first()).is_some_and(|b| b.top() <= edge + px(0.5));
            if bottom.replace(now) != now || tight.replace(fills) != fills {
                let me = me.clone();
                cx.defer(move |cx| {
                    me.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        };
        let slot = div().relative().on_children_prepainted(measured);
        let body = div().id("share-card").track_focus(&self.focus).occlude();
        let shared = self
            .shares
            .read_with(cx, |s, _| s.shared.clone())
            .ok()
            .flatten();
        let Some(shared) = shared else {
            return slot.child(body);
        };
        let choice = shared.choice;
        let (live, sound) = {
            let voice = self.models.read(cx).voice.read(cx);
            (voice.screen() == ScreenShareState::On, voice.share_sound())
        };
        let (sound_text, with_sound) = sound_words(sound);
        let sound_name = match sound {
            SoundShareState::On => "share-card-sound-on",
            SoundShareState::Starting => "share-card-sound-starting",
            _ => "share-card-sound-off",
        };
        let shares = self.shares.clone();
        let set = move |choice: ShareChoice, cx: &mut App| {
            shares.update(cx, |s, cx| s.set_choice(choice, cx)).ok();
        };
        let mode = segments(
            "share-card-mode",
            modes(false),
            choice.mode,
            {
                let set = set.clone();
                move |mode, cx| set(choice.running_in(mode), cx)
            },
            cx,
        );
        let quality = segments(
            "share-card-quality",
            qualities(choice, true),
            choice.quality,
            {
                let set = set.clone();
                move |quality, cx| set(ShareChoice { quality, ..choice }, cx)
            },
            cx,
        );
        // In a low window this scrolls between the title and the buttons.
        let rest = div()
            .id("share-card-rest")
            .debug_selector(|| "share-card-rest".into())
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .when(!shared.name.is_empty(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "share-card-name".into())
                        .flex_none()
                        .truncate()
                        .text_color(c.text_muted)
                        .child(shared.name.clone()),
                )
            })
            .child(self.view(cx))
            .child(
                div()
                    .flex_none()
                    .mt(px(10.))
                    .flex()
                    .gap(px(6.))
                    .child(pill(size_text(choice.quality), false, cx))
                    .child(pill(rate_text(choice.rate(choice.fps)), false, cx))
                    .child(
                        pill(sound_text, with_sound, cx).debug_selector(move || sound_name.into()),
                    ),
            )
            .children(sending::line(live, &self.models, &self.actions, window, cx))
            .when(
                matches!(shared.share.source, ScreenSource::Desktop { .. }),
                |d| {
                    d.child(
                        div()
                            .flex_none()
                            .mt(px(10.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(words(Key::ShareAllSound))
                            .child(div().debug_selector(|| "share-card-sound".into()).child(
                                Toggle::new("share-card-sound", choice.sound).on_change(
                                    move |sound, _, cx| set(ShareChoice { sound, ..choice }, cx),
                                ),
                            )),
                    )
                },
            )
            .child(heading(Key::ShareModeHeading, cx))
            .child(mode.flex_none())
            .child(heading(Key::ShareQualityHeading, cx))
            .child(quality.flex_none());
        let body = body
            .debug_selector(|| "share-card".into())
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.with(cx, ScreenShares::close_card);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.with(cx, ScreenShares::clicked_outside);
            }))
            .w(WIDTH)
            .when_some(self.bottom.get(), |d, bottom| d.max_h(bottom - t.space.s2))
            .overflow_y_scroll()
            .p(px(14.))
            .flex()
            .flex_col()
            .text_size(t.text.xs)
            .rounded(px(10.))
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border_strong)
            .shadow_lg()
            .child(title(shared.share.source, live, cx))
            .child(rest)
            .child(self.buttons(cx));
        let arrow = (!self.tight.get()).then(|| self.button.read(cx).arrow(ArrowInk::strong(cx)));
        slot.child(body).children(arrow)
    }
}
