//! What the panel does where room is short: many people scroll, and the
//! popup's row has "Ring again" as an icon.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, WeakEntity, div, px,
};
use owncord_ui::kit::IconName;
use owncord_ui::{Key, Text, Theme};

use super::super::shell::ServerShell;
use super::{CallPanel, CallPlace, Look, Shown, call_button, face};

/// How many people get a big avatar.
const BIG: usize = 4;

impl CallPanel {
    /// "Ring again" in the row.
    pub(super) fn ring_in_row(&self, s: &Shown, cx: &mut Context<Self>) -> AnyElement {
        match self.place {
            CallPlace::Popup => Self::ring_icon(s, cx),
            CallPlace::Main => Self::ring_again(s, cx),
        }
    }

    /// The same without words, for the popup: its one row has to hold the
    /// reason and every button.
    fn ring_icon(s: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let look = if s.connected { Look::Lit } else { Look::Off };
        let label = Text::new(Key::CallRingAgain).resolve();
        call_button("call-ring-again", IconName::Phone, label, look, 32., cx)
            .when(s.connected, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.ring(cx)))
            })
            .into_any_element()
    }

    pub(super) fn ring(&self, cx: &mut App) {
        if let Some(s) = &self.shown {
            self.chat.ring_call(s.session, s.dm, cx);
        }
    }

    /// Everybody with their picture; those who do not fit are a scroll away.
    pub(super) fn stage(
        s: &Shown,
        shell: &WeakEntity<ServerShell>,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let size = if s.people.len() > BIG { 48. } else { 72. };
        let people = div()
            .w_full()
            // Centred while they fit; more of them scroll from the first.
            .min_h_full()
            .flex()
            .flex_wrap()
            .items_center()
            .content_center()
            .justify_center()
            .gap(px(12.))
            .children(s.people.iter().map(|p| {
                div()
                    .w(px(size + 52.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .child(face(p, size, c.bg_tertiary, (shell, s.session), cx))
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(p.label()),
                    )
            }));
        div()
            .id("call-stage")
            .debug_selector(|| "call-stage".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .px(t.space.s4)
            .overflow_y_scroll()
            .child(people)
    }
}
