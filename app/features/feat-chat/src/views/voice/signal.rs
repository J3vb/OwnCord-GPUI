//! The connection in the voice panel: signal bars and the ping, which open
//! the connection card (UI-66) above the panel.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/widget/{statsPane,deckPopover}.ts`.

use std::rc::Rc;

use gpui::{
    Anchor, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, anchored, canvas, deferred,
    div, point, prelude::FluentBuilder as _, px,
};
use owncord_ui::kit::tooltip;
use owncord_ui::{Key, Text, Theme};

use super::VoicePanelView;
use crate::views::connection_card::{ABOVE, EDGE, card_width};
use crate::views::ping::{quality_look, signal_bars};

impl VoicePanelView {
    /// The bars and the ping: a dash until the call measured one.
    pub(super) fn signal(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let link = self.models.read(cx).voice.read(cx).link();
        let quality = link.as_ref().and_then(|l| l.quality);
        let ink = quality.map_or(c.text_muted, |q| quality_look(q, cx).0);
        let ms = link.filter(|_| quality.is_some()).and_then(|l| l.ping_ms);
        let ping = ms.map_or_else(
            || SharedString::from("\u{2014}"),
            |ms| {
                Text::new(Key::VoicePanelPing)
                    .arg("ms", ms.to_string())
                    .resolve()
            },
        );
        let (at, open) = (Rc::clone(&self.ping_at), self.card.is_some());
        owncord_ui::pressable(div().id("voice-ping"), cx)
            .debug_selector(|| "voice-ping".into())
            .relative()
            .flex_none()
            .px(px(4.))
            .py(px(2.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(t.radius.sm)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_active))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_card(cx)))
            .child(signal_bars(quality, 14., cx))
            .child(ping)
            .child(
                canvas(move |b, _, _| at.set(b), |_, (), _, _| {})
                    .absolute()
                    .size_full()
                    .inset_0(),
            )
            .map(|d| {
                if !open {
                    return d.tooltip(tooltip(Text::new(Key::LinkOpen).resolve()));
                }
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(t.radius.sm)
                        .border_1()
                        .border_color(c.accent),
                )
            })
    }

    /// The card, above the panel with its middle over the bars.
    pub(super) fn card(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let card = self.card.clone()?;
        let at = Rc::clone(&self.ping_at);
        let me = cx.entity().downgrade();
        let left = at.get().center().x - card_width(window) / 2. - self.panel_left.get();
        let shown = div()
            .on_mouse_down_out(move |ev, _, cx| {
                if !at.get().contains(&ev.position) {
                    drop(me.update(cx, |p, cx| p.close_card(cx)));
                }
            })
            .child(card);
        let anchored = anchored()
            .anchor(Anchor::BottomLeft)
            .offset(point(left, -ABOVE))
            .snap_to_window_with_margin(EDGE)
            .child(shown);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(deferred(anchored).with_priority(1)),
        )
    }

    /// Notes where the panel's left edge is, for the card.
    pub(super) fn note_left(&self) -> impl IntoElement + use<> {
        let left = Rc::clone(&self.panel_left);
        canvas(move |b, _, _| left.set(b.left()), |_, (), _, _| {})
            .absolute()
            .size_full()
            .inset_0()
    }
}
