//! The question before an age-restricted channel (UI-112): it stands in
//! place of the messages and the message box until the viewer agrees, and a
//! line above the messages takes the consent back afterwards. The session
//! asks for nothing of such a channel meanwhile.
//!
//! The rules and the look are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/content-consent/NsfwGate.ts`.

use std::collections::HashSet;

use gpui::{
    AnyElement, App, Context, EntityId, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, Toast, ToastKind};

use super::shell::ServerShell;

type Place = (SessionId, ChannelId);

/// The shell's state for the question.
pub(crate) struct AgeGate {
    /// The question itself, not its button: a stray Enter is no consent.
    focus: FocusHandle,
    /// The channel asked about.
    asked: Option<Place>,
    /// Choices on their way to the server.
    saving: HashSet<Place>,
    /// The channel whose agreement the server did not take.
    failed: Option<Place>,
    /// The last dialog that showed something of a channel or thread.
    dialog: Option<(Place, EntityId)>,
}

impl AgeGate {
    pub(crate) fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle(),
            asked: None,
            saving: HashSet::new(),
            failed: None,
            dialog: None,
        }
    }
}

impl ServerShell {
    /// The channel the main pane is about: the open one, or the one the
    /// question is about.
    pub(crate) fn main_channel(&self) -> Option<ChannelId> {
        let asked = self.age_gate.asked.map(|(_, channel)| channel);
        self.open_channel().or(asked)
    }

    /// Whether the question stands in place of the messages.
    pub(crate) fn asks_age(&self) -> bool {
        self.age_gate.asked.is_some()
    }

    /// The dialog `view` shows something of `channel` (or a thread): it
    /// closes when the channel does.
    pub(super) fn dialog_shows(&mut self, session: SessionId, channel: ChannelId, view: EntityId) {
        self.age_gate.dialog = Some(((session, channel), view));
    }

    /// Whether `channel`, or the channel of thread `channel`, waits for the
    /// viewer to agree.
    fn is_age_gated(&self, (session, channel): Place, cx: &App) -> bool {
        let m = self.models.read(cx);
        let thread = m.threads.read(cx).get(session, channel);
        let channel = thread.map_or(channel, |t| t.parent);
        (m.channel(session, channel)).is_some_and(|c| c.needs_age_consent())
    }

    /// Closes what shows messages of a channel that closed, wherever the
    /// user is: the search results and a dialog.
    fn close_age_gated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.search_panel.as_ref().is_some_and(|p| {
            let mut hits = p.hit_channels();
            hits.any(|c| self.is_age_gated((p.session, c), cx))
        });
        if found {
            self.replace_search_panel(window, cx);
        }
        if let Some((place, view)) = self.age_gate.dialog
            && self.is_age_gated(place, cx)
        {
            self.age_gate.dialog = None;
            (self.overlay.clone()).update(cx, |o, cx| o.close(view, window, cx));
        }
    }

    /// Follows the main pane to `target`: returns it when it may open. A
    /// channel the viewer has not agreed to view closes with all that shows
    /// its content, and the question comes up.
    pub(super) fn sync_age_gate(
        &mut self,
        target: Option<Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Place> {
        self.close_age_gated(window, cx);
        let asked = target.filter(|place| self.is_age_gated(*place, cx));
        if asked.is_some() {
            self.close_popout(cx);
            self.close_thread(cx);
        }
        if asked != self.age_gate.asked {
            self.age_gate.failed = None;
            self.age_gate.asked = asked;
            if asked.is_some() {
                let closes = self.open.as_ref().map(|o| (o.session, o.channel)) == asked;
                self.replace_search_panel(window, cx);
                // Consent withdrawn elsewhere takes the focus from its own
                // message box only, and a call view without a chat shows no
                // question.
                if (!closes || self.composer.is_focused(window, cx))
                    && self.models.read(cx).chat_shown(cx)
                {
                    window.focus(&self.age_gate.focus, cx);
                }
            }
        }
        target.filter(|_| asked.is_none())
    }

    fn set_age_consent(&mut self, (session, channel): Place, agreed: bool, cx: &mut Context<Self>) {
        let place = (session, channel);
        if !self.age_gate.saving.insert(place) {
            return;
        }
        self.age_gate.failed = None;
        let answer = self.chat.set_age_consent(session, channel, agreed, cx);
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            this.update(cx, |s, cx| {
                s.age_gate.saving.remove(&place);
                if result.is_err() {
                    if !agreed {
                        let text = Text::new(Key::AgeWithdrawFailed);
                        Toast::new(ToastKind::Error, text).show(cx);
                    } else if s.age_gate.asked == Some(place) {
                        s.age_gate.failed = Some(place);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Go back, or Escape: the channel shown before, else the first one
    /// without a question. Returns whether a question showed.
    pub(super) fn decline_age(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((session, channel)) = self.age_gate.asked else {
            return false;
        };
        let m = self.models.read(cx);
        if !m.chat_shown(cx) {
            return false;
        }
        let navigator = m.navigator.clone();
        let opens = |c: &ChannelId| {
            *c != channel
                && (m.channel(session, *c)).map_or_else(
                    || m.direct.read(cx).is_dm(session, *c),
                    |row| !row.needs_age_consent(),
                )
        };
        let to = (navigator.read(cx).recent(session).iter().copied())
            .find(opens)
            .or_else(|| m.tree_of(session, cx)?.first_text_channel());
        navigator.update(cx, |n, cx| {
            if n.decline_channel(session, channel, to) {
                cx.notify();
            }
        });
        true
    }
}

/// The question, when the main pane's channel asks it.
pub(super) fn question(shell: &ServerShell, cx: &Context<ServerShell>) -> Option<AnyElement> {
    let place = shell.age_gate.asked?;
    let name = (shell.models.read(cx).channel(place.0, place.1)).map(|c| c.name.to_string())?;
    let saving = shell.age_gate.saving.contains(&place);
    let failed = shell.age_gate.failed == Some(place);
    let t = *Theme::of(cx);
    let c = t.colors;
    let (agree, back) = (cx.entity().downgrade(), cx.entity().downgrade());
    let line = |text: Key| div().w_full().child(Text::new(text).resolve());
    let actions = div()
        .mt(t.space.s3)
        .flex()
        .gap(t.space.s2)
        .child(div().debug_selector(|| "age-back".into()).child(
            Button::new("age-back", ButtonKind::Secondary, Text::new(Key::AgeBack)).on_click(
                move |_, cx| {
                    back.update(cx, |s, cx| s.decline_age(cx)).ok();
                },
            ),
        ))
        .child(
            div().debug_selector(|| "age-view".into()).child(
                Button::new(
                    "age-view",
                    ButtonKind::Primary,
                    Text::new(if saving { Key::AgeSaving } else { Key::AgeView }),
                )
                .disabled(saving)
                .on_click(move |_, cx| {
                    (agree.update(cx, |s, cx| s.set_age_consent(place, true, cx))).ok();
                }),
            ),
        );
    let card = div()
        .w_full()
        .max_w(px(420.))
        .my_auto()
        .flex()
        .flex_col()
        .items_center()
        .gap(t.space.s2)
        .text_center()
        .text_color(c.text_muted)
        .child(
            div()
                .size(px(64.))
                .flex_none()
                .rounded_full()
                .bg(c.bg_hover)
                .flex()
                .items_center()
                .justify_center()
                .text_color(c.yellow)
                .child(icon(IconName::ShieldAlert).size(px(28.))),
        )
        .child(
            div()
                .w_full()
                .text_size(t.text.xl)
                .font_weight(FontWeight::BOLD)
                .text_color(c.header_primary)
                .child(Text::new(Key::AgeTitle).arg("channel", name).resolve()),
        )
        .child(line(Key::AgeBody).text_size(t.text.md))
        .child(line(Key::AgeScope).text_size(t.text.xs))
        .when(failed, |d| {
            d.child(
                line(Key::AgeFailed)
                    .debug_selector(|| "age-failed".into())
                    .text_size(t.text.sm)
                    .text_color(c.text_danger),
            )
        })
        .child(actions);
    Some(
        div()
            .id("age-gate")
            .debug_selector(|| "age-gate".into())
            .track_focus(&shell.age_gate.focus)
            .size_full()
            .p(t.space.s6)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .child(card)
            .into_any_element(),
    )
}

/// The line above the messages of a channel the viewer agreed to view.
pub(super) fn bar(shell: &ServerShell, cx: &Context<ServerShell>) -> Option<AnyElement> {
    let open = shell.open.as_ref()?;
    let place = (open.session, open.channel);
    (shell.models.read(cx).channel(place.0, place.1)).filter(|c| c.nsfw)?;
    let saving = shell.age_gate.saving.contains(&place);
    let t = *Theme::of(cx);
    let c = t.colors;
    let me = cx.entity().downgrade();
    Some(
        div()
            .debug_selector(|| "age-bar".into())
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(t.space.s3)
            .px(t.space.s4)
            .py(px(6.))
            .border_b_1()
            .border_color(c.border)
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(
                icon(IconName::ShieldAlert)
                    .size(px(14.))
                    .flex_none()
                    .text_color(c.yellow),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(160.))
                    .child(Text::new(Key::AgeAgreed).resolve()),
            )
            .child(
                div()
                    .id("age-withdraw")
                    .debug_selector(|| "age-withdraw".into())
                    .flex_none()
                    .text_color(c.text_link)
                    .when(saving, |d| d.opacity(0.7))
                    .when(!saving, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.underline())
                            .on_click(move |_, _, cx| {
                                (me.update(cx, |s, cx| s.set_age_consent(place, false, cx))).ok();
                            })
                    })
                    .child(Text::new(Key::AgeWithdraw).resolve()),
            )
            .into_any_element(),
    )
}

/// The mark on an age-restricted channel's row in the sidebar.
pub(super) fn mark(channel: ChannelId, cx: &App) -> AnyElement {
    div()
        .id(("age-mark", channel.get().unsigned_abs()))
        .debug_selector(move || format!("age-mark-{channel}"))
        .flex_none()
        .tooltip(tooltip(Text::new(Key::AgeMark).resolve()))
        .child(
            icon(IconName::ShieldAlert)
                .size(px(13.))
                .text_color(Theme::of(cx).colors.text_muted),
        )
        .into_any_element()
}
