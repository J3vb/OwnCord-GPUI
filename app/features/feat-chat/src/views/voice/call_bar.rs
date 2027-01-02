//! The call above the messages of a phone (UI-270): who is in it and how long
//! it lasts, while its own view is not on the screen. A tap opens that view.
//! Mute and Leave are in the bars below.
//!
//! The looks are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/PhoneCallBar.ts` and
//! `Client/src/styles/app/phone-call-bar.css`.

use std::sync::Arc;
use std::time::Instant;

use gpui::{
    App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, div, px,
};
use owncord_client::types::{SessionId, UserId};
use owncord_services::{Spot, avatar_picture};
use owncord_ui::voice::{call_name, phase_line};
use owncord_ui::{Avatar, Key, Text, Theme};
use owncord_viewmodel::{PanelPhase, ViewModels, format_call_timer, now_unix_ms};

use super::each_second;
use crate::views::call_panel::panel_shows;
use crate::views::shell::ServerShell;

/// How many faces it shows.
const FACES: usize = 3;
/// How wide a face is.
const FACE: f32 = 28.;

/// Somebody in the call: who, their name and their picture's path.
type Face = (UserId, Arc<str>, Option<Arc<str>>);

/// What the bar shows, but for the time.
#[derive(PartialEq)]
struct Shown {
    session: SessionId,
    name: SharedString,
    /// What goes in place of the people and the time while not connected.
    state: Option<SharedString>,
    people: usize,
    faces: Vec<Face>,
}

/// The bar.
pub struct CallBar {
    models: Entity<ViewModels>,
    shown: Option<Shown>,
    tick: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
}

fn shown(m: &ViewModels, cx: &App) -> Option<Shown> {
    let call = m.voice.read(cx);
    let panel = call.panel(Instant::now())?;
    let people = m.call_grid.read(cx).people();
    let state = (panel.phase != PanelPhase::Connected)
        .then(|| phase_line(panel.phase, panel.session, m, cx).0);
    Some(Shown {
        session: panel.session,
        name: call_name(call),
        state,
        // The user is in it, also before the server says so.
        people: people.len().max(1),
        faces: (people.iter().take(FACES))
            .map(|p| (p.user, Arc::clone(&p.name), p.avatar.clone()))
            .collect(),
    })
}

impl CallBar {
    /// The bar of the call of `models`.
    pub fn new(models: Entity<ViewModels>, cx: &mut Context<Self>) -> Self {
        let m = models.read(cx);
        let (voice, grid) = (m.voice.clone(), m.call_grid.clone());
        let shown = shown(m, cx);
        Self {
            shown,
            models,
            tick: None,
            _subscriptions: [
                cx.observe(&voice, |this, _, cx| this.follow(cx)),
                cx.observe(&grid, |this, _, cx| this.follow(cx)),
            ],
        }
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let now = shown(self.models.read(cx), cx);
        if now != self.shown {
            self.shown = now;
            cx.notify();
        }
    }

    /// The second line: who is in the call and for how long, or what it waits
    /// for.
    fn detail(&mut self, cx: &mut Context<Self>) -> Option<SharedString> {
        let shown = self.shown.as_ref()?;
        if let Some(state) = &shown.state {
            self.tick = None;
            return Some(state.clone());
        }
        let people = match shown.people {
            1 => Text::new(Key::CallBarPerson),
            n => Text::new(Key::CallBarPeople).arg("count", n.to_string()),
        };
        let lasts = (self.models.read(cx).voice.read(cx))
            .panel(Instant::now())?
            .elapsed;
        let now = now_unix_ms();
        self.tick = Some(each_second::next(now, cx));
        let time = format_call_timer(each_second::on_the_second(lasts, now));
        Some(
            Text::new(Key::CallBarDetail)
                .arg("people", people.resolve())
                .arg("time", time)
                .resolve(),
        )
    }

    fn faces(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let shown = self.shown.as_ref()?;
        let edge = Theme::of(cx).colors.bg_secondary;
        let faces = shown.faces.iter().enumerate().map(|(n, (user, name, at))| {
            let picture = (at.as_ref())
                .and_then(|a| avatar_picture(shown.session, a, Spot("call-bar", user.get())));
            div()
                .ml(px(if n == 0 { 0. } else { -8. }))
                .rounded_full()
                .border_2()
                .border_color(edge)
                .child(Avatar::new(name.clone(), px(FACE)).picture(picture))
        });
        Some(div().flex().flex_none().children(faces.collect::<Vec<_>>()))
    }
}

impl Render for CallBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (Some(detail), Some(faces)) = (self.detail(cx), self.faces(cx)) else {
            self.tick = None;
            return div().into_any_element();
        };
        let name = self.shown.as_ref().map(|s| s.name.clone());
        let t = *Theme::of(cx);
        let c = t.colors;
        let models = self.models.clone();
        let line = |text| div().truncate().child(text);
        owncord_ui::pressable(div().id("call-bar"), cx)
            .debug_selector(|| "call-bar".into())
            .flex_none()
            .m(t.space.s2)
            .p(px(6.))
            .pl(t.space.s2)
            .min_h(px(56.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(t.radius.lg)
            .border_1()
            .border_color(c.green)
            .bg(c.bg_secondary.blend(c.green.opacity(0.14)))
            .cursor_pointer()
            .on_click(move |_, _, cx| models.update(cx, |m, cx| m.open_call(cx)))
            .child(faces)
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .children(name.map(|name| {
                        line(name)
                            .text_size(t.text.md)
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                    }))
                    .child(
                        line(detail)
                            .debug_selector(|| "call-bar-detail".into())
                            .text_size(t.text.sm)
                            .text_color(c.text_positive),
                    ),
            )
            .into_any_element()
    }
}

impl ServerShell {
    /// The bar of the call the user is in, on a phone that does not show the
    /// call itself.
    pub(in crate::views) fn call_bar(&self, window: &Window, cx: &App) -> Option<Entity<CallBar>> {
        let m = self.models.read(cx);
        let (session, channel) = m.voice.read(cx).place()?;
        let hidden = !Self::on_phone(window, cx)
            || m.call_open(cx)
            || panel_shows(m, session, channel, window, cx);
        (!hidden).then(|| self.call_bar.clone())
    }

    /// The bar for a new shell of `models`.
    pub(in crate::views) fn new_call_bar(
        models: &Entity<ViewModels>,
        cx: &mut Context<Self>,
    ) -> Entity<CallBar> {
        let models = models.clone();
        cx.new(|cx| CallBar::new(models, cx))
    }
}
