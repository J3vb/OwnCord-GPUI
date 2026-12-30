//! A DM's call as one row: in the popup, folded in the main pane, and as the
//! strip that joins a call others are in.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/direct-messages/dm-call/dmCallPopupRender.ts` and
//! `dmCallRender.ts` beside it (`renderLive`, `renderCollapsed`).

use gpui::{
    Context, FontWeight, InteractiveElement as _, ParentElement as _, SharedString, Styled as _,
    div, prelude::FluentBuilder as _, px,
};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::DmCallView;

use super::face::{SMALL, face};
use super::{CallPanel, CallPlace, Shown, caption, status};

/// The least width of the words; the buttons go below them in a narrow popup.
const WORDS: f32 = 120.;

impl CallPanel {
    /// Two lines: the first strong.
    fn two_lines(
        title: SharedString,
        sub: SharedString,
        cx: &gpui::App,
    ) -> [gpui::Stateful<gpui::Div>; 2] {
        let t = Theme::of(cx);
        let c = t.colors;
        let line = |id: &'static str| div().id(id).debug_selector(move || id.into()).truncate();
        [
            line("call-row-title")
                .text_size(t.text.md)
                .font_weight(FontWeight::BOLD)
                .text_color(c.header_primary)
                .child(title),
            line("call-row-sub")
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(sub),
        ]
    }

    /// "Connected · 01:23 · anna is speaking", which goes on below where it does
    /// not fit.
    fn one_line(s: &Shown, timer: &SharedString, cx: &gpui::App) -> gpui::Div {
        let t = Theme::of(cx);
        let c = t.colors;
        let (text, _) = status(s, false, cx);
        let speaks = s.speaker().map(|p| {
            let says = Text::new(Key::CallSpeaking).arg("name", p.label());
            div()
                .debug_selector(|| "call-row-speaks".into())
                .max_w_full()
                .truncate()
                .child(format!("· {}", says.resolve()))
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(4.))
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(
                div()
                    .max_w_full()
                    .flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .debug_selector(|| "call-row-title".into())
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(text),
                    )
                    .child(div().flex_none().child(format!("· {timer}"))),
            )
            .children(speaks)
    }

    /// The call as one row. While its tiles show above it they say who is
    /// there.
    pub(super) fn row(&self, s: &Shown, timer: &SharedString, cx: &mut Context<Self>) -> gpui::Div {
        let t = *Theme::of(cx);
        let live = matches!(s.view, DmCallView::Live { .. });
        let popup = self.place == CallPlace::Popup;
        let faces = (s.people.iter())
            // A call folded away shows who is in it.
            .filter(|p| live || !p.wanted() || matches!(s.view, DmCallView::Incoming(_)))
            .filter(|_| !(popup && s.tiles))
            .map(|p| face(p, SMALL, (&self.shell, s.session), cx))
            .collect::<Vec<_>>();
        let words = div()
            .debug_selector(|| "call-row-words".into())
            .flex_1()
            .flex_basis(px(WORDS))
            .min_w_0();
        let words = match &s.view {
            DmCallView::Incoming(_) => {
                let [title, sub] = caption(s).unwrap_or_default();
                words.children(Self::two_lines(title, sub, cx))
            }
            DmCallView::Live { .. } => {
                let hint = s.leaves.clone().map_or_else(
                    || Text::new(Key::CallJoinHint),
                    |leaves| Text::new(Key::CallSwitchHint).arg("channel", leaves),
                );
                let title = Text::new(Key::CallInProgress).resolve();
                words.children(Self::two_lines(title, hint.resolve(), cx))
            }
            _ => words.child(Self::one_line(s, timer, cx)),
        };
        let again = popup && matches!(s.view, DmCallView::Unanswered(_));
        div()
            .debug_selector(|| "call-row".into())
            .flex_none()
            .w_full()
            .px(t.space.s3)
            .py(t.space.s2)
            .when(live, |d| d.pt_0())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .when(!faces.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .gap(px(6.))
                        .p(px(6.))
                        .children(faces),
                )
            })
            .child(words)
            .map(|d| {
                if live {
                    return d.child(Self::join_button(s, cx));
                }
                d.child(
                    div()
                        .flex_none()
                        .ml_auto()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .children(self.row_buttons(s, cx)),
                )
            })
            .when(again, |d| d.child(Self::ring_again(s, cx)))
    }
}
