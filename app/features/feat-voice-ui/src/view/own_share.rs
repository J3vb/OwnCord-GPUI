//! The card over the user's own shared screen in the call (UI-240): what goes
//! out, what holds it back, Hide preview and Stop.
//!
//! After `buildSelfCover` in J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/videoGrid/gridTileBuild.ts`, the texts of
//! `streamInfo.ts` beside it and `Client/src/styles/app/video.css`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, Render, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, black, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{SessionId, StreamCopy, StreamInfo, StreamLimit, VideoSource};
use owncord_ui::components::live_badge;
use owncord_ui::kit::tooltip;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::ViewModels;

use super::call_view::CallView;
use super::stream_info::Reading;
use super::watching::height_text;
use crate::share::{ScreenShares, pill, rate_text, sound_words, what_text, words};

/// In a tile narrower than this only the title, the chips and the buttons
/// stay.
const SMALL: Pixels = px(320.);

/// The cover of the user's own shared screen, which is `source` in the call
/// of `session`.
#[derive(IntoElement)]
struct Cover {
    view: Entity<CallView>,
    session: SessionId,
    source: VideoSource,
    /// Tab stops at its buttons.
    keyed: bool,
}

struct OwnShare {
    models: Entity<ViewModels>,
    shares: Entity<ScreenShares>,
    reading: Reading,
    small: Rc<Cell<bool>>,
    keyed: bool,
    hide: Rc<dyn Fn(&mut Window, &mut App)>,
    _subscriptions: [Subscription; 2],
}

impl CallView {
    /// The card over `source`, the user's own shared screen.
    pub(super) fn own_share(
        &self,
        source: VideoSource,
        keyed: bool,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        Some(Cover {
            view: cx.entity(),
            session: self.grid(cx).place()?.0,
            source,
            keyed,
        })
    }
}

impl RenderOnce for Cover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let own = window.use_keyed_state("own-share", cx, |_, cx| {
            let (models, shares, watch) = {
                let view = self.view.read(cx);
                let watch = view.actions.videos().watch_info(self.session, self.source);
                (view.models.clone(), view.shares.clone(), watch)
            };
            let voice = models.read(cx).voice.clone();
            let (view, source) = (self.view.downgrade(), self.source);
            OwnShare {
                _subscriptions: [
                    cx.observe(&voice, |_, _, cx| cx.notify()),
                    cx.observe(&shares, |_, _, cx| cx.notify()),
                ],
                models,
                shares,
                reading: Reading::new(watch, cx),
                small: Rc::default(),
                keyed: false,
                hide: Rc::new(move |window, cx| {
                    view.update(cx, |v, cx| {
                        v.keys_to_tile(source, window, cx);
                        v.play(source, false, cx);
                    })
                    .ok();
                }),
            }
        });
        if own.read(cx).keyed != self.keyed {
            own.update(cx, |own, _| own.keyed = self.keyed);
        }
        own
    }
}

/// "3" or "2.5": a whole number stays whole.
fn mbps(bps: u64) -> String {
    let tenths = (bps + 50_000) / 100_000;
    match (tenths / 10, tenths % 10) {
        (whole, 0) => whole.to_string(),
        (whole, tenth) => format!("{whole}.{tenth}"),
    }
}

/// The last line: how many pictures the screen gives, what holds the share
/// back, and what encodes it. Empty until something is known.
fn line(info: &StreamInfo) -> SharedString {
    let limit = match info.limit {
        Some(StreamLimit::Unwatched) => Some(Text::new(Key::ShareUnwatched)),
        Some(StreamLimit::Computer) => Some(Text::new(Key::OwnShareCpu)),
        Some(StreamLimit::Upload) => Some(Text::new(Key::OwnShareBandwidth)),
        Some(StreamLimit::Server(bps)) => {
            Some(Text::new(Key::OwnShareServer).arg("value", mbps(bps)))
        }
        // Before the second reading nothing is known to be well.
        None => info.bps.map(|_| Text::new(Key::OwnShareNotLimited)),
        _ => Some(Text::new(Key::OwnShareOther)),
    };
    let captured = info
        .captured
        .map(|fps| Text::new(Key::OwnShareCapture).arg("fps", fps.to_string()));
    let parts = [
        captured.map(|t| t.resolve()),
        limit.map(|t| t.resolve()),
        info.codec.as_deref().map(SharedString::new),
        info.encoder.as_deref().map(SharedString::new),
    ];
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    parts.join(" \u{b7} ").into()
}

/// A line for each size that goes out, when there are more.
fn copies(copies: &[StreamCopy]) -> Option<SharedString> {
    let line = |copy: &StreamCopy| match copy.fps {
        None => Text::new(Key::OwnSharePaused)
            .arg("height", copy.size.height.to_string())
            .resolve(),
        fps => height_text(copy.size, fps),
    };
    let lines: Vec<_> = copies.iter().map(line).collect();
    (lines.len() > 1).then(|| lines.join("\n").into())
}

impl OwnShare {
    /// One of the two buttons, in its colours and those under the pointer.
    fn button(
        &self,
        id: &'static str,
        label: Key,
        (fill, hover, ink): (Hsla, Hsla, Hsla),
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        let t = Theme::of(cx);
        owncord_ui::pressable(div().id(id), cx)
            .debug_selector(move || id.into())
            .tab_stop(self.keyed)
            .min_h(px(30.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded(t.radius.sm)
            .bg(fill)
            .hover(move |s| s.bg(hover))
            .cursor_pointer()
            .text_size(t.text.xs)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink)
            .whitespace_nowrap()
            .child(words(label))
    }

    fn buttons(&self, cx: &App) -> impl IntoElement + use<> {
        let c = Theme::of(cx).colors;
        let (hide, shares) = (Rc::clone(&self.hide), self.shares.downgrade());
        let quiet = (c.bg_active, c.bg_hover, c.text_normal);
        let ends = (c.danger_fill, c.danger_fill_hover, c.on_fill);
        div()
            .id("own-share-buttons")
            // A press on a button is not one on the tile.
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .ml_auto()
            .flex_none()
            .flex()
            .gap(px(6.))
            .child(
                self.button("own-share-hide", Key::ShareHidePreview, quiet, cx)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        hide(window, cx);
                    }),
            )
            .child(
                self.button("own-share-stop", Key::MusicBarStop, ends, cx)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        shares.update(cx, ScreenShares::stop).ok();
                    }),
            )
    }

    fn chips(&self, info: &StreamInfo, cx: &App) -> impl IntoElement + use<> {
        let sound = self.models.read(cx).voice.read(cx).share_sound();
        let (sound, on) = sound_words(sound);
        let size = info.size.map(|size| height_text(size, None));
        let rate = info.fps.filter(|_| size.is_some()).map(rate_text);
        div()
            .flex()
            .gap(px(6.))
            .children(size.map(|size| pill(size, false, cx)))
            .children(rate.map(|rate| pill(rate, false, cx)))
            .child(pill(sound, on, cx))
    }
}

impl Render for OwnShare {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let info = self.reading.now();
        let (title, name) = what_text(self.shares.read(cx));
        let small = self.small.get();
        let (me, was) = (cx.entity().downgrade(), Rc::clone(&self.small));
        let measured = move |bounds: Vec<Bounds<Pixels>>, _: &mut Window, cx: &mut App| {
            // The card has its padding around it in the tile.
            let now = (bounds.first()).is_some_and(|b| b.size.width + px(16.) < SMALL);
            if was.replace(now) != now {
                let me = me.clone();
                cx.defer(move |cx| {
                    me.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        };
        let muted = |text: SharedString| {
            div()
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(text)
        };
        let line = line(&info);
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(live_badge(cx))
            .child(
                div()
                    .debug_selector(|| "own-share-title".into())
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.md)
                    .font_weight(FontWeight(650.))
                    .text_color(c.header_primary)
                    .child(title),
            );
        let row = div()
            .mt(px(8.))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(self.chips(&info, cx))
            .child(self.buttons(cx));
        let card = div()
            .debug_selector(|| "own-share".into())
            .w_full()
            .max_w(px(460.))
            .max_h_full()
            .overflow_hidden()
            .px(px(16.))
            .py(px(14.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .border_1()
            .border_color(c.border)
            .rounded(t.radius.lg)
            .bg(c.bg_tertiary.opacity(0.88))
            .shadow_md()
            .child(head)
            .when(!small && !name.is_empty(), |d| {
                d.child(muted(name).truncate())
            })
            .child(row)
            .when(!small && !line.is_empty(), |d| {
                d.child(
                    muted(line)
                        .id("own-share-line")
                        .debug_selector(|| "own-share-line".into())
                        .when_some(copies(&info.copies), |d, all| d.tooltip(tooltip(all))),
                )
            });
        div()
            .absolute()
            .inset_0()
            .p(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .bg(black().opacity(0.6))
            .on_children_prepainted(measured)
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::types::PictureSize;

    use super::*;

    #[test]
    fn the_line_says_what_holds_the_share_back() {
        let info = |limit| StreamInfo {
            captured: Some(60),
            bps: Some(2_100_000),
            codec: Some("VP8".into()),
            encoder: Some("libvpx".into()),
            limit,
            ..StreamInfo::default()
        };
        for (limit, says) in [
            (None, "Not limited"),
            (Some(StreamLimit::Computer), "Limited by CPU"),
            (Some(StreamLimit::Upload), "Limited by bandwidth"),
            (
                Some(StreamLimit::Server(3_000_000)),
                "Limited by server to 3 Mbps",
            ),
            (
                Some(StreamLimit::Server(2_460_000)),
                "Limited by server to 2.5 Mbps",
            ),
            (Some(StreamLimit::Unwatched), "Nobody is watching"),
        ] {
            let all = format!("Capture 60 fps \u{b7} {says} \u{b7} VP8 \u{b7} libvpx");
            assert_eq!(line(&info(limit)), all);
        }
    }

    /// Edge case: what is not known yet is left out, not guessed.
    #[test]
    fn the_line_waits_for_what_it_says() {
        assert_eq!(line(&StreamInfo::default()), "");
        let first = StreamInfo {
            codec: Some("VP8".into()),
            ..StreamInfo::default()
        };
        assert_eq!(line(&first), "VP8");
    }

    #[test]
    fn each_size_has_a_line_when_there_are_more() {
        let copy = |height, fps| StreamCopy {
            size: PictureSize {
                width: height * 16 / 9,
                height,
            },
            fps,
        };
        let (full, half) = (copy(1080, Some(24)), copy(720, None));
        assert_eq!(copies(&[full]), None);
        let both = copies(&[full, half]).unwrap();
        assert_eq!(both, "1080p \u{b7} 24 fps\n720p paused");
    }
}
