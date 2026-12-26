//! The bottom bar under the page of a server whose session ended, while the
//! user is in a call on another server (UI-173): the own part of the user
//! bar, and beside it where the call is, how long it runs and Leave.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window, div, px,
};
use owncord_services::{Spot, member_picture};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::voice::{phase_line, tone_color};
use owncord_ui::{Avatar, Key, ServerIcon, Text, Theme, ThemeTokens, name_tooltip, streamer};
use owncord_viewmodel::{ServerEntry, ViewModels, VoicePanel, format_call_timer};

use super::chrome::{own_buttons, own_lines};
use super::shell::ServerShell;

/// The green time of the call, its own view: it draws itself again when the
/// second changes.
pub(crate) struct CallTimer {
    models: Entity<ViewModels>,
    tick: Option<Task<()>>,
}

impl CallTimer {
    pub(crate) fn new(models: Entity<ViewModels>) -> Self {
        Self { models, tick: None }
    }
}

impl Render for CallTimer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let call = self.models.read(cx).voice.read(cx).panel(Instant::now());
        let elapsed = call.map(|p| p.elapsed).unwrap_or_default();
        let into = Duration::from_nanos(u64::from(elapsed.subsec_nanos()));
        let wait = Duration::from_secs(1).saturating_sub(into);
        // Scheduled from here: a bar that is not drawn wakes nobody.
        self.tick = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        }));
        let t = Theme::of(cx);
        div()
            .debug_selector(|| "ended-call-timer".into())
            .flex_none()
            .px(px(9.))
            .py(px(2.))
            .rounded_full()
            .bg(t.colors.green.opacity(0.16))
            .text_size(t.text.sm)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.text_positive)
            .child(format_call_timer(elapsed))
    }
}

/// One of the bar's two cards.
fn card(d: Div, t: &ThemeTokens) -> Div {
    d.h_full()
        .rounded(t.radius.lg)
        .bg(t.colors.bg_secondary)
        .border_1()
        .border_color(t.colors.border)
        .flex()
        .items_center()
}

/// Where the call is, how long it runs and Leave.
fn call_card(shell: &ServerShell, server: &ServerEntry, call: &VoicePanel, cx: &App) -> Div {
    let m = shell.models.read(cx);
    let t = *Theme::of(cx);
    let c = t.colors;
    let room = (m.voice.read(cx).channel_name())
        .map(|n| SharedString::from(n.to_string()))
        .unwrap_or_default();
    let name = streamer::server_text(&server.key, &server.name, cx);
    let on = Text::new(Key::EndedCallServer)
        .arg("server", name)
        .resolve();
    let face = ServerIcon::new(server.key.to_string(), server.name.to_string(), px(26.));
    let (phase, tone) = phase_line(call.phase, call.session, m, cx);
    let (chat, session) = (Rc::clone(&shell.chat), call.session);

    card(div(), &t)
        .debug_selector(|| "ended-call".into())
        .relative()
        .flex_1()
        .min_w_0()
        .pl(px(13.))
        .pr(px(9.))
        .gap(px(11.))
        .child(
            // G-370: an overlay whose only border is its top one, so the
            // accent follows the rounded corners.
            div()
                .absolute()
                .top(px(-1.))
                .left(px(-1.))
                .right(px(-1.))
                .bottom(px(-1.))
                .rounded(t.radius.lg)
                .border_t_2()
                .border_color(c.accent),
        )
        .child(
            div()
                .id("ended-call-state")
                .flex_none()
                .text_color(tone_color(tone, cx))
                .tooltip(tooltip(phase.clone()))
                .child(icon(IconName::Wifi).size(px(18.))),
        )
        .child(face)
        .child(
            div()
                .id("ended-call-place")
                .flex_1()
                .min_w_0()
                .tooltip(name_tooltip(room.clone(), Some(on.clone())))
                .child(own_lines(room, on, &t)),
        )
        .child(shell.halted.timer())
        .child(
            owncord_ui::pressable_on(div().id("ended-call-leave"), c.on_fill)
                .debug_selector(|| "ended-call-leave".into())
                .flex_none()
                .w(px(38.))
                .h(px(32.))
                .rounded(t.radius.md)
                .flex()
                .items_center()
                .justify_center()
                .bg(c.danger_fill)
                .text_color(c.on_fill)
                .cursor_pointer()
                .hover(move |s| s.bg(c.danger_fill_hover))
                .tooltip(tooltip(Text::new(Key::VoiceLeave).resolve()))
                .on_click(move |_, _, cx| chat.leave_voice(session, cx))
                .child(icon(IconName::PhoneOff).size(px(17.))),
        )
}

/// The bar, while the server on screen ended and the call is on another one.
pub(crate) fn bar(shell: &ServerShell, cx: &mut Context<ServerShell>) -> Option<AnyElement> {
    let m = shell.models.read(cx);
    let shown = m.navigator.read(cx).session()?;
    let servers = m.servers.read(cx);
    servers.entry(shown)?.ended?;
    let call = m.voice.read(cx).panel(Instant::now())?;
    // The call of a session goes with it.
    let server = (call.session != shown).then(|| servers.entry(call.session))??;

    let t = *Theme::of(cx);
    let c = t.colors;
    let name: SharedString = (m.own_name(server, cx))
        .map(|n| SharedString::from(n.to_string()))
        .unwrap_or_default();
    let own = shell.presence_on(server, cx);
    let picture = server.user.and_then(|user| {
        let spot = Spot("ended-call", 0);
        member_picture(m, call.session, user, spot, cx)
    });
    let call_card = call_card(shell, server, &call, cx);

    let user_card = card(div(), &t)
        .debug_selector(|| "user-bar".into())
        .w(t.layout.sidebar_width)
        .flex_none()
        .px(t.space.s2)
        .gap(t.space.s2)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(t.space.s2)
                .px(t.space.s1)
                .child(
                    Avatar::new(name.clone(), px(32.))
                        .picture(picture)
                        .status(own.status, c.bg_secondary),
                )
                .child(own_lines(name, own.line(), &t)),
        )
        .children(own_buttons(shell, cx));
    Some(
        div()
            .h(t.layout.bottom_bar_height)
            .flex_none()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .p(t.space.s2)
            .child(owncord_ui::toast::above_here())
            .child(user_card)
            .child(call_card)
            .into_any_element(),
    )
}
