//! The call of a DM, between its header and its messages (UI-63): who is in
//! it, the call's buttons, and what to do when it rings or nobody came. While
//! somebody shows video the call's tiles are in it, and the conversation goes
//! on below. The main pane's panel can be dragged taller and folded to one
//! row; the DM popup always shows the row, with the tiles above it.
//!
//! A DM call is presence in the DM's voice channel, so this draws what the
//! view models already hold ([`DmCallView`]). After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/direct-messages/DmCallPanel.ts` and `dm-call/`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, WeakEntity, Window,
    div, px,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::kit::IconName;
use owncord_ui::theme::DM_TILES_H;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::{DmCallView, ViewModels, format_call_timer, now_unix_ms};

pub(super) use self::header::{HeaderCall, call_header_button, video_call_item};
use self::height::Edge;
use super::shell::ServerShell;
use super::voice::secured_chip;
use super::voice_rooms::each_second;
use crate::ChatActions;

mod button;
mod controls;
mod face;
mod header;
mod height;
mod row;
mod shown;

use shown::{Person, Presence, Shown, caption, shown, status};

/// The least height that shows the pictures and the buttons, and what the two
/// lines between them add.
const LEAST_H: f32 = 228.;
const CAPTION_H: f32 = 44.;
/// The tiles' share of the popup, and what they leave to the rest of it.
const POPUP_TILES: f32 = 0.42;
const POPUP_REST: f32 = 260.;

/// Where a panel is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPlace {
    /// Above the main pane's messages.
    Main,
    /// In the DM popup, as one row.
    Popup,
}

/// The panel; draws nothing while the DM has no call.
pub struct CallPanel {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    shell: WeakEntity<ServerShell>,
    place: CallPlace,
    shown: Option<Shown>,
    edge: Edge,
    /// The height of the popup it is in.
    popup_h: Cell<f32>,
    tick: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl CallPanel {
    /// The panel of `place`; mute and deafen go through `shell`.
    pub fn new(
        models: Entity<ViewModels>,
        chat: Rc<dyn ChatActions>,
        shell: WeakEntity<ServerShell>,
        place: CallPlace,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (calls, servers, voice) = (m.calls.clone(), m.servers.clone(), m.voice.clone());
        let grid = m.call_grid.clone();
        let (direct, members, navigator) = (
            m.direct.clone(),
            m.shown_members().clone(),
            m.navigator.clone(),
        );
        let subs = vec![
            cx.observe(&calls, |this: &mut Self, _, cx| this.follow(cx)),
            cx.observe(&servers, |this, _, cx| this.follow(cx)),
            cx.observe(&voice, |this, _, cx| this.follow(cx)),
            cx.observe(&grid, |this, _, cx| this.follow(cx)),
            cx.observe(&direct, |this, _, cx| this.follow(cx)),
            cx.observe(&members, |this, _, cx| this.follow(cx)),
            cx.observe(&navigator, |this, _, cx| this.follow(cx)),
        ];
        let mut this = Self {
            models,
            chat,
            shell,
            place,
            shown: None,
            edge: Edge::new(cx),
            popup_h: Cell::default(),
            tick: None,
            _subscriptions: subs,
        };
        this.follow(cx);
        this
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let now = shown(self.models.read(cx), self.place, cx);
        if now != self.shown {
            if now.as_ref().map(|s| s.dm) != self.shown.as_ref().map(|s| s.dm) {
                self.edge.let_go();
            }
            self.shown = now;
            cx.notify();
        }
    }
}

/// Whether a panel on screen shows the call of the DM `channel`: it answers
/// a ring there, so no card does.
pub(super) fn panel_shows(
    m: &ViewModels,
    session: SessionId,
    channel: ChannelId,
    window: &Window,
    cx: &App,
) -> bool {
    let nav = m.navigator.read(cx);
    let covered = nav.settings().is_some() || m.call_grid.read(cx).covers();
    if nav.session() != Some(session) || covered {
        return false;
    }
    let popup = nav.open_dm() == Some(channel) && !super::direct::DirectDock::narrow(window, cx);
    (popup || nav.main_channel_shown() == Some(channel))
        && m.direct.read(cx).is_dm(session, channel)
}

impl CallPanel {
    /// The height of the popup that this panel is drawn in now.
    pub(super) fn set_popup_height(&self, height: f32) {
        self.popup_h.set(height);
    }

    /// Whether the user can fold the panel now.
    fn folds(&self, s: &Shown) -> bool {
        self.place == CallPlace::Main
            && matches!(
                s.view,
                DmCallView::Outgoing { .. } | DmCallView::Connected { .. }
            )
    }

    fn fold_button(s: &Shown, cx: &mut Context<Self>) -> gpui::Div {
        let (glyph, label) = if s.folded {
            (IconName::ChevronDown, Key::CallUnfold)
        } else {
            (IconName::ChevronUp, Key::CallFold)
        };
        let ground = Theme::of(cx).colors.bg_active;
        let (me, folded) = (cx.entity().downgrade(), !s.folded);
        div()
            .flex_none()
            .debug_selector(|| "call-fold".into())
            .child(
                Button::new("call-fold", ButtonKind::Secondary, Text::new(label))
                    .leading_icon(glyph)
                    .fine(ground, cx)
                    .on_click(move |_, cx| {
                        me.update(cx, |this, cx| this.fold(folded, cx)).ok();
                    }),
            )
    }

    fn fold(&self, folded: bool, cx: &mut App) {
        let grid = self.models.read(cx).call_grid.clone();
        grid.update(cx, |g, cx| {
            if g.set_folded(folded) {
                cx.notify();
            }
        });
    }

    /// What the call does and how long it lasts, over everything.
    fn top(&self, s: &Shown, timer: &SharedString, cx: &mut Context<Self>) -> gpui::Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (text, color) = status(s, true, cx);
        let in_call = !matches!(s.view, DmCallView::Incoming(_) | DmCallView::Live { .. });
        div()
            .flex_none()
            .w_full()
            .px(t.space.s3)
            .py(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .child(
                div()
                    .debug_selector(|| "call-status".into())
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .text_color(color)
                    .child(text),
            )
            .when(s.secured, |d| {
                d.child(secured_chip("call-secured", s.not_decrypted, cx))
            })
            .when(in_call, |d| {
                d.child(
                    div()
                        .debug_selector(|| "call-timer".into())
                        .flex_none()
                        .child(timer.clone()),
                )
            })
            .child(div().flex_1())
            .when(self.folds(s), |d| d.child(Self::fold_button(s, cx)))
    }

    /// The call's tiles, while they show here.
    fn tiles(&self, s: &Shown, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyView> {
        let shell = self.shell.upgrade().filter(|_| s.tiles)?;
        shell.update(cx, |shell, cx| shell.call_tiles(window, cx))
    }

    /// The popup's panel: the row, with the tiles above it.
    fn in_popup(
        &self,
        frame: gpui::Stateful<gpui::Div>,
        s: &Shown,
        timer: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let popup = self.popup_h.get();
        let height = (POPUP_TILES * popup).min(popup - POPUP_REST).max(0.);
        let live = matches!(s.view, DmCallView::Live { .. });
        let tiles = self.tiles(s, window, cx).map(|view| {
            div()
                .debug_selector(|| "call-video".into())
                .flex_none()
                .w_full()
                .h(px(height))
                .child(view)
        });
        frame
            .children(tiles)
            .when(live, |d| d.child(self.top(s, timer, cx)))
            .child(self.row(s, timer, cx))
    }

    /// The time in the call, and draws it again each second while it counts.
    fn timer(&mut self, s: &Shown, cx: &mut Context<Self>) -> SharedString {
        let now = cx.background_executor().now();
        let elapsed = s.since.map(|since| now.saturating_duration_since(since));
        let now = now_unix_ms();
        self.tick = elapsed.map(|_| each_second::next(now, cx));
        let elapsed = elapsed.map(|e| each_second::on_the_second(e, now));
        format_call_timer(elapsed.unwrap_or_default()).into()
    }
}

/// What somebody has to know: who calls, or why nobody came.
fn caption_lines([title, sub]: [SharedString; 2], cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .debug_selector(|| "call-caption".into())
        .flex_none()
        .max_w_full()
        .px(t.space.s4)
        .flex()
        .flex_col()
        .items_center()
        .gap(px(2.))
        .child(
            div()
                .text_size(t.text.lg)
                .font_weight(FontWeight::BOLD)
                .text_color(c.header_primary)
                .child(title),
        )
        .child(
            div()
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(sub),
        )
}

impl Render for CallPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(s) = self.shown.clone() else {
            self.tick = None;
            return div().into_any_element();
        };
        let t = *Theme::of(cx);
        let c = t.colors;
        let timer = self.timer(&s, cx);
        let frame = div()
            // The buttons of another DM's panel are others.
            .id(SharedString::from(format!(
                "call-panel-{:?}-{}",
                s.session, s.dm
            )))
            .debug_selector(|| "call-panel".into())
            .relative()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .bg(c.bg_tertiary)
            .border_b_1()
            .border_color(c.border);
        if self.place == CallPlace::Popup {
            return (self.in_popup(frame, &s, &timer, window, cx)).into_any_element();
        }
        if matches!(s.view, DmCallView::Live { .. }) {
            let top = self.top(&s, &timer, cx);
            let row = self.row(&s, &timer, cx);
            return frame.child(top).child(row).into_any_element();
        }
        let caption = caption(&s);
        let least = if s.tiles {
            f32::from(DM_TILES_H)
        } else {
            LEAST_H + if caption.is_some() { CAPTION_H } else { 0. }
        };
        let size = owncord_ui::room(window);
        let bars = t.layout.above_panels(size) + t.layout.below_panels();
        let pane = f32::from(size.height - bars);
        let room = f32::from(t.layout.dm_call_room(size));
        let folds = self.folds(&s);
        if (folds && s.folded) || room < least {
            let unfolds = folds && room >= least;
            let row = self.row(&s, &timer, cx);
            let row = row.when(unfolds, |d| d.child(Self::fold_button(&s, cx)));
            return frame.child(row).into_any_element();
        }
        let height = self.height(pane, (least, room), cx);
        let stage = match self.tiles(&s, window, cx) {
            Some(view) => div()
                .debug_selector(|| "call-video".into())
                .flex_1()
                .min_h_0()
                .w_full()
                .child(view)
                .into_any_element(),
            None => Self::stage(&s, &self.shell, cx).into_any_element(),
        };
        frame
            .h(px(height))
            .child(self.top(&s, &timer, cx))
            .child(stage)
            .children(caption.map(|lines| caption_lines(lines, cx)))
            .child(
                div()
                    .debug_selector(|| "call-buttons".into())
                    .flex_none()
                    .px(t.space.s3)
                    .pt(t.space.s2)
                    .pb(px(14.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .children(self.buttons(&s, cx)),
            )
            .children(self.resizer(height, (least, room), window, cx))
            .into_any_element()
    }
}
