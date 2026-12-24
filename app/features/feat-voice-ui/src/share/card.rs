//! What the share button shows while a screen is shared (UI-157): what the
//! others see, how it is sent, another source, and Stop.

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
use owncord_ui::components::live_badge;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, Key, Theme, Toggle};
use owncord_viewmodel::ViewModels;

use super::{ScreenShares, ShareChoice, modes, qualities, rate_text, segments, size_text, words};
use crate::CallActions;
use crate::focus::Back;
use crate::surface::{Surface, open};

/// The card.
pub struct ShareCard {
    models: Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    shares: WeakEntity<ScreenShares>,
    /// What the others see, unless it is hidden.
    picture: Option<(Entity<Surface>, Subscription)>,
    /// Where it ends in the window: it has the room above that.
    bottom: Rc<Cell<Option<Pixels>>>,
    focus: FocusHandle,
    /// What had the focus before.
    back: Option<Back>,
    _subscriptions: Vec<Subscription>,
}

impl ShareCard {
    pub(super) fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        shares: WeakEntity<ScreenShares>,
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
                let view = self
                    .actions
                    .videos()
                    .open(session, VideoSource { user, kind });
                let surface = open(view, window, cx);
                let corners = Theme::of(cx).radius.md;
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
        let button = owncord_ui::pressable(div().id("share-preview-toggle"), cx)
            .debug_selector(|| "share-preview-toggle".into())
            .px(t.space.s2)
            .py(px(3.))
            .rounded(t.radius.sm)
            .bg(gpui::black().opacity(0.7))
            .hover(|s| s.bg(gpui::black()))
            .text_size(t.text.sm)
            .text_color(gpui::white())
            .cursor_pointer()
            .child(words(label))
            .on_click(move |_, window, cx| {
                me.update(cx, |this, cx| this.show_picture(!shown, window, cx))
                    .ok();
            });
        let Some((surface, _)) = &self.picture else {
            return div().flex().child(button).into_any_element();
        };
        let waiting = !surface.read(cx).has_picture();
        div()
            .debug_selector(|| "share-preview".into())
            .relative()
            .w_full()
            .h(px(172.))
            // In a low window it gives way before the rest has to scroll.
            .min_h(px(96.))
            .rounded(t.radius.md)
            .overflow_hidden()
            .bg(c.bg_tertiary)
            .child(surface.clone())
            .child(
                div()
                    .absolute()
                    .top(px(6.))
                    .left(px(6.))
                    .px(t.space.s2)
                    .py(px(2.))
                    .rounded(t.radius.sm)
                    .bg(gpui::black().opacity(0.7))
                    .text_size(t.text.sm)
                    .text_color(gpui::white())
                    .child(words(if waiting {
                        Key::ShareStarting
                    } else {
                        Key::ShareWhatOthersSee
                    })),
            )
            .child(div().absolute().bottom(px(6.)).right(px(6.)).child(button))
            .into_any_element()
    }
}

fn pill(text: SharedString, good: bool, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    let c = t.colors;
    let ink = if good { c.text_positive } else { c.text_normal };
    div()
        .px(t.space.s2)
        .py(px(1.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(if good {
            ink.opacity(0.5)
        } else {
            c.border_strong
        })
        .text_size(t.text.sm)
        .text_color(ink)
        .child(text)
}

fn heading(key: Key, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(words(key))
}

impl Render for ShareCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (me, bottom) = (cx.entity().downgrade(), Rc::clone(&self.bottom));
        let measured = move |bounds: Vec<Bounds<Pixels>>, _: &mut Window, cx: &mut App| {
            let now = bounds.first().map(Bounds::bottom);
            if bottom.replace(now) != now {
                let me = me.clone();
                cx.defer(move |cx| {
                    me.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        };
        let slot = div().on_children_prepainted(measured);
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
        let (sound_key, sound_name) = match sound {
            SoundShareState::On => (Key::ShareSoundOn, "share-card-sound-on"),
            SoundShareState::Starting => (Key::ShareSoundStarting, "share-card-sound-starting"),
            _ => (Key::ShareSoundOff, "share-card-sound-off"),
        };
        let what = match shared.source {
            ScreenSource::Screen { .. } => Key::ShareCardScreen,
            ScreenSource::Desktop { .. } => Key::ShareCardAny,
            _ => Key::ShareCardWindow,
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
            qualities(choice, false),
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
            .gap(t.space.s2)
            .when(!shared.name.is_empty(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "share-card-name".into())
                        .flex_none()
                        .truncate()
                        .text_size(t.text.sm)
                        .text_color(c.text_muted)
                        .child(shared.name.clone()),
                )
            })
            .child(self.view(cx))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(pill(size_text(choice.quality), false, cx))
                    .child(pill(rate_text(choice.rate(choice.fps)), false, cx))
                    .child(
                        pill(words(sound_key), sound == SoundShareState::On, cx)
                            .debug_selector(move || sound_name.into()),
                    ),
            )
            .when(matches!(shared.source, ScreenSource::Desktop { .. }), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(t.text.sm)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(c.text_normal)
                        .child(words(Key::ShareAllSound))
                        .child(div().debug_selector(|| "share-card-sound".into()).child(
                            Toggle::new("share-card-sound", choice.sound).on_change(
                                move |sound, _, cx| set(ShareChoice { sound, ..choice }, cx),
                            ),
                        )),
                )
            })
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
            .w(px(330.))
            .when_some(self.bottom.get(), |d, bottom| d.max_h(bottom - t.space.s2))
            .overflow_y_scroll()
            .p(t.space.s3)
            .flex()
            .flex_col()
            .gap(t.space.s2)
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border_strong)
            .shadow_lg()
            .child(
                div()
                    .debug_selector(|| "share-card-title".into())
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    // On its way, or the desktop still asks what to share.
                    .child(if live {
                        div()
                            .debug_selector(|| "share-card-live".into())
                            .child(live_badge(cx))
                    } else {
                        pill(words(Key::ShareStarting), false, cx)
                            .debug_selector(|| "share-card-starting".into())
                    })
                    .child(
                        div()
                            .text_size(t.text.md)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(words(what)),
                    ),
            )
            .child(rest)
            .child(
                div()
                    .flex_none()
                    .mt(t.space.s1)
                    .flex()
                    .gap(t.space.s2)
                    .child(
                        div()
                            .debug_selector(|| "share-change".into())
                            .flex_1()
                            .child(
                                Button::new(
                                    "share-change",
                                    ButtonKind::Secondary,
                                    owncord_ui::Text::new(Key::ShareChange),
                                )
                                .leading_icon(IconName::Monitor)
                                .full_width()
                                .on_click({
                                    let shares = self.shares.clone();
                                    move |window, cx| {
                                        shares.update(cx, |s, cx| s.pick(true, window, cx)).ok();
                                    }
                                }),
                            ),
                    )
                    .child(
                        div().debug_selector(|| "share-stop".into()).flex_1().child(
                            Button::new(
                                "share-stop",
                                ButtonKind::Danger,
                                owncord_ui::Text::new(Key::ShareStop),
                            )
                            .leading_icon(IconName::Square)
                            .full_width()
                            .on_click({
                                let shares = self.shares.clone();
                                move |_, cx| {
                                    shares.update(cx, |s, cx| s.stop(cx)).ok();
                                }
                            }),
                        ),
                    ),
            );
        slot.child(body)
    }
}
