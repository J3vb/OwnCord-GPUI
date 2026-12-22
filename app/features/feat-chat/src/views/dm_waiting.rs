//! The notice above a DM's composer while the other person may still have to
//! accept the user's message request. Only a hint: the call buttons keep
//! working, as an acceptance reaches the sender through nothing the server
//! sends.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/direct-messages/pendingRequestNotice.ts`.

use gpui::{
    App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, UserText};
use owncord_viewmodel::ViewModels;

use super::call_panel::CallPlace;

/// Who `channel` waits for, when it is a 1:1 DM whose other person may not
/// have accepted the user's message request.
pub(super) fn waits_for(
    m: &ViewModels,
    session: SessionId,
    channel: ChannelId,
    cx: &App,
) -> Option<SharedString> {
    if !m.calls.read(cx).waiting(session, channel) {
        return None;
    }
    let entry = m.direct.read(cx).entry(session, channel)?;
    (!entry.row.is_group).then(|| UserText::new(entry.title.to_string()).0)
}

/// The notice; draws nothing in any other conversation.
pub struct WaitingNotice {
    models: Entity<ViewModels>,
    place: CallPlace,
    shown: Option<SharedString>,
    _subscriptions: [Subscription; 3],
}

impl WaitingNotice {
    /// The notice of `place`'s conversation.
    pub fn new(models: Entity<ViewModels>, place: CallPlace, cx: &mut Context<Self>) -> Self {
        let m = models.read(cx);
        let (calls, direct, navigator) = (m.calls.clone(), m.direct.clone(), m.navigator.clone());
        let subs = [
            cx.observe(&calls, |this: &mut Self, _, cx| this.follow(cx)),
            cx.observe(&direct, |this, _, cx| this.follow(cx)),
            cx.observe(&navigator, |this, _, cx| this.follow(cx)),
        ];
        let mut this = Self {
            models,
            place,
            shown: None,
            _subscriptions: subs,
        };
        this.follow(cx);
        this
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let nav = m.navigator.read(cx);
        let channel = match self.place {
            CallPlace::Main => nav.main_channel(),
            CallPlace::Popup => nav.open_dm(),
        };
        let now = (nav.session().zip(channel)).and_then(|(s, c)| waits_for(m, s, c, cx));
        if now != self.shown {
            self.shown = now;
            cx.notify();
        }
    }
}

impl Render for WaitingNotice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        div().flex_none().children(self.shown.clone().map(|name| {
            div()
                .debug_selector(|| "dm-waiting".into())
                .mx(t.space.s3)
                .mb(t.space.s1)
                .px(t.space.s3)
                .py(t.space.s2)
                .flex()
                .items_center()
                .gap(t.space.s3)
                .rounded(t.radius.md)
                .border_1()
                .border_color(c.border)
                .bg(c.bg_secondary)
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(icon(IconName::Clock).size(px(18.)).flex_none())
                .child(
                    div()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.text_normal)
                                .child(Text::new(Key::DmWaiting).arg("name", name).resolve()),
                        )
                        .child(Text::new(Key::DmWaitingCalls).resolve()),
                )
        }))
    }
}
