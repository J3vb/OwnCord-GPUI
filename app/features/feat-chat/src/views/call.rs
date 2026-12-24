//! The call in the main pane (UI-68, UI-69): the call view another feature
//! draws, the chat of the voice channel in a column on its right, and the
//! edge between them, which drags. A pane too narrow for both has the chat
//! below the call.

use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, Context, DispatchPhase, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Size,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, canvas, div,
    prelude::FluentBuilder as _, px, relative,
};
use owncord_client::types::{ChannelId, SessionId, UserId};
use owncord_ui::{Key, Text, Theme, ThemeTokens};
use owncord_viewmodel::VoiceParticipant;

use super::call_card::may_join;
use super::shell::{Fold, ServerShell};
use super::voice::CallButtons;

/// The least width of the chat beside the call.
const CHAT_MIN: f32 = 240.;
/// The least the call keeps beside it.
const CALL_MIN: f32 = 360.;
/// The chat's share of the height when it is below the call.
const CHAT_BELOW: f32 = 0.42;
/// The width of the edge to drag.
const EDGE: f32 = 6.;

/// Builds a view, once per window.
pub type BuildView = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;
/// Builds the volumes of what one person shares.
pub type BuildVolumes = Rc<dyn Fn(SessionId, UserId, &mut Window, &mut App) -> AnyView>;
/// Keeps the chat's width in pixels.
pub type KeepWidth = Rc<dyn Fn(u32, &mut App)>;
/// Builds a small piece of a view, each time it is drawn.
pub type Piece = Rc<dyn Fn() -> AnyElement>;
/// A button's handler.
pub type Press = Rc<dyn Fn(&mut Window, &mut App)>;

/// The parts of a call another feature draws in the shell.
#[derive(Clone)]
pub struct CallParts {
    /// The call view, in the main pane.
    pub view: BuildView,
    /// The camera preview, above the voice panel; it draws nothing while it
    /// is closed.
    pub preview: BuildView,
    /// The voice panel's camera button.
    pub camera: Press,
    /// The arrow on that button, which lists the cameras.
    pub camera_arrow: Piece,
    /// The voice panel's share button; `None` where no screen can be shared.
    pub screen: Option<Press>,
    /// The voice panel's music button.
    pub music: Press,
    /// Whose music the user listens to, in the voice panel; it draws nothing
    /// while they listen to nobody.
    pub listening: BuildView,
    /// The pickers of a screen and of an app with sound, over the whole
    /// window; it draws nothing while both are closed.
    pub picker: BuildView,
    /// The mini player, over the whole window; it draws nothing while the
    /// user watches no shared screen elsewhere.
    pub mini: BuildView,
    /// How loud what a person shares plays, in their volume menu; it draws
    /// nothing while they share no sound in the user's call.
    pub volumes: BuildVolumes,
    /// The user dragged the chat to another width.
    pub keep_width: KeepWidth,
}

/// The built parts of one shell.
pub(crate) struct CallSlots {
    parts: CallParts,
    view: Option<AnyView>,
    preview: AnyView,
    picker: AnyView,
    mini: AnyView,
    /// The space for the call and its chat at the last frame.
    room: Rc<std::cell::Cell<Size<Pixels>>>,
    /// The edge being dragged: where it was pressed, and the width then.
    drag: Option<(Pixels, f32)>,
    /// The width while the edge is dragged.
    live: Option<f32>,
    /// The call was in the main pane at the last frame.
    shown: bool,
    _grid: Subscription,
}

/// The chat's width beside a call in a pane `room` wide, or `None` when it
/// goes below.
fn chat_width(want: f32, room: f32) -> Option<f32> {
    (room >= CHAT_MIN + CALL_MIN).then(|| want.clamp(CHAT_MIN, room - CALL_MIN))
}

impl ServerShell {
    /// Shows calls with `parts`.
    #[must_use]
    pub fn with_call(
        mut self,
        parts: CallParts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        self.set_call(parts, window, cx);
        self
    }

    /// As [`Self::with_call`], on a shell that is open.
    pub fn set_call(&mut self, parts: CallParts, window: &mut Window, cx: &mut Context<Self>) {
        let calls = CallButtons {
            camera: Rc::clone(&parts.camera),
            arrow: Rc::clone(&parts.camera_arrow),
            screen: parts.screen.clone(),
            music: Rc::clone(&parts.music),
            listening: (parts.listening)(window, cx),
        };
        self.voice_panel
            .update(cx, |p, cx| p.set_call_buttons(calls, cx));
        let grid = self.models.read(cx).call_grid.clone();
        self.call = Some(CallSlots {
            preview: (parts.preview)(window, cx),
            picker: (parts.picker)(window, cx),
            mini: (parts.mini)(window, cx),
            parts,
            view: None,
            room: Rc::default(),
            drag: None,
            live: None,
            shown: false,
            // The first camera of a DM call opens it, the last one closes it.
            _grid: cx.observe(&grid, |this, _, cx| {
                let open = this.models.read(cx).call_open(cx);
                if this.call.as_ref().is_some_and(|c| c.shown != open) {
                    cx.notify();
                }
            }),
        });
    }

    /// The camera preview, above the lower left corner of what it is in.
    pub(crate) fn call_preview(&self, t: &ThemeTokens) -> Option<gpui::Div> {
        let preview = self.call.as_ref()?.preview.clone();
        let at = div().absolute().left(t.space.s2).bottom(t.space.s2);
        Some(at.child(gpui::deferred(preview)))
    }

    /// The preview, while its place above the voice panel is folded away.
    pub(crate) fn narrow_preview(&self, fold: Fold, t: &ThemeTokens) -> Option<gpui::Div> {
        let folded = fold == Fold::Narrow && !self.sidebar_overlay;
        folded.then(|| self.call_preview(t)).flatten()
    }

    /// What the camera button does.
    pub(crate) fn camera_press(&self) -> Option<Press> {
        self.call.as_ref().map(|c| Rc::clone(&c.parts.camera))
    }

    /// What the share button does.
    pub(crate) fn screen_press(&self) -> Option<Press> {
        self.call.as_ref().and_then(|c| c.parts.screen.clone())
    }

    /// What the music button does.
    pub(crate) fn music_press(&self) -> Option<Press> {
        self.call.as_ref().map(|c| Rc::clone(&c.parts.music))
    }

    /// The pickers of what to share, for over the window.
    pub(crate) fn share_picker(&self) -> Option<AnyView> {
        self.call.as_ref().map(|c| c.picker.clone())
    }

    /// The volumes of what `user` shares, for in their volume menu.
    pub(crate) fn shared_volumes(
        &self,
        session: SessionId,
        user: UserId,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyView> {
        let build = Rc::clone(&self.call.as_ref()?.parts.volumes);
        Some(build(session, user, window, cx))
    }

    /// The mini player, for over the window.
    pub(crate) fn mini_player(&self) -> Option<AnyView> {
        self.call.as_ref().map(|c| c.mini.clone())
    }

    /// The call view, while the main pane shows the call.
    pub(crate) fn call_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        let open = self.models.read(cx).call_open(cx);
        let slots = self.call.as_mut()?;
        slots.shown = open;
        if !open {
            return None;
        }
        if slots.view.is_none() {
            slots.view = Some((slots.parts.view)(window, cx));
        }
        slots.view.clone()
    }

    /// Whether a click on `person` in `channel` shows what they share. Music
    /// alone is heard in the call only.
    pub(crate) fn click_shows(
        &self,
        channel: ChannelId,
        person: &VoiceParticipant,
        cx: &App,
    ) -> bool {
        let m = self.models.read(cx);
        let here = (m.navigator.read(cx).session()).map(|s| (s, channel));
        let in_call = here.is_some() && m.voice.read(cx).place() == here;
        person.camera || person.live || (person.music && in_call)
    }

    /// A click on somebody with a video in a voice channel: their screen, else
    /// their camera, goes on the stage. Out of that call the user joins it
    /// first, as with a click on the channel.
    ///
    /// After J3vb/OwnCord `Client/src/features/channels/voiceSidebarRows.ts`
    /// (`onParticipantClick`, AGPL-3.0).
    pub fn click_participant(&mut self, channel: ChannelId, user: UserId, cx: &mut Context<Self>) {
        let models = self.models.clone();
        let m = models.read(cx);
        let Some(session) = m.navigator.read(cx).session() else {
            return;
        };
        if self.call.is_none() {
            return;
        }
        if m.voice.read(cx).place() == Some((session, channel)) {
            models.update(cx, |m, cx| m.show_person(user, cx));
            self.sidebar_overlay = false;
            cx.notify();
            return;
        }
        let joins = may_join(m, session, channel, cx);
        self.click_voice_channel(channel, cx);
        if joins {
            let voice = models.read(cx).voice.clone();
            voice.update(cx, |v, _| v.watch_next(Some((session, channel, user))));
        }
    }

    fn wanted_width(&self, cx: &App) -> f32 {
        #[expect(clippy::cast_precision_loss, reason = "a width on the screen")]
        let kept = self.models.read(cx).call_grid.read(cx).choices().chat_width as f32;
        self.call.as_ref().and_then(|c| c.live).unwrap_or(kept)
    }

    fn drag_edge(&mut self, to: Pixels, down: bool, cx: &mut Context<Self>) {
        let Some(slots) = &mut self.call else {
            return;
        };
        let Some((from, start)) = slots.drag else {
            return;
        };
        if !down {
            // The button came up outside the window.
            self.end_edge(cx);
            return;
        }
        let room = f32::from(slots.room.get().width);
        slots.live = chat_width(start - f32::from(to - from), room);
        cx.notify();
    }

    fn end_edge(&mut self, cx: &mut Context<Self>) {
        let Some(slots) = &mut self.call else {
            return;
        };
        if slots.drag.take().is_none() {
            return;
        }
        if let Some(width) = slots.live.take() {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a width on the screen: positive and small"
            )]
            let width = width.round() as u32;
            // At once in the view, then in the settings.
            let models = self.models.clone();
            let choices = models.read(cx).call_grid.read(cx).choices();
            models.update(cx, |m, cx| {
                m.set_call_choices(
                    owncord_viewmodel::CallViewChoices {
                        chat_width: width,
                        ..choices
                    },
                    cx,
                );
            });
            (slots.parts.keep_width)(width, cx);
        }
        cx.notify();
    }
}

/// The call view with the chat beside it or below it.
pub(crate) fn call_pane(
    shell: &ServerShell,
    view: AnyView,
    chat: gpui::Div,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let c = Theme::of(cx).colors;
    let Some(slots) = &shell.call else {
        return view.into_any_element();
    };
    let with_chat = shell.models.read(cx).chat_shown(cx);
    let room = f32::from(slots.room.get().width);
    let beside = chat_width(shell.wanted_width(cx), room);
    let (cell, me) = (Rc::clone(&slots.room), cx.entity().downgrade());
    let measure = canvas(
        move |bounds, _, cx| {
            if cell.replace(bounds.size).width != bounds.size.width {
                let me = me.clone();
                cx.defer(move |cx| drop(me.update(cx, |_, cx| cx.notify())));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0();
    let pane = div()
        .debug_selector(|| "call-pane".into())
        .relative()
        .flex_1()
        .min_h_0()
        .flex()
        .child(measure);
    if !with_chat {
        return pane.child(view).into_any_element();
    }
    let call = div().flex_1().min_w_0().min_h_0().child(view);
    let Some(width) = beside else {
        return pane
            .flex_col()
            .child(call)
            .child(
                chat.debug_selector(|| "call-chat-below".into())
                    .flex_none()
                    .h(relative(CHAT_BELOW))
                    .border_t_1()
                    .border_color(c.border),
            )
            .into_any_element();
    };
    let dragging = slots.drag.is_some();
    let edge = div()
        .id("call-chat-edge")
        .debug_selector(|| "call-chat-edge".into())
        .flex_none()
        .w(px(EDGE))
        .h_full()
        .cursor_ew_resize()
        .border_l_1()
        .border_color(c.border)
        .hover(move |s| s.bg(c.accent))
        .when(dragging, |d| d.bg(c.accent))
        .tooltip(owncord_ui::kit::tooltip(
            Text::new(Key::CallChatResize).resolve(),
        ))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                if let Some(slots) = &mut this.call {
                    slots.drag = Some((ev.position.x, width));
                }
                cx.notify();
            }),
        );
    pane.child(call)
        .child(edge)
        .child(
            chat.debug_selector(|| "call-chat-beside".into())
                .flex_none()
                .h_full()
                .w(px(width)),
        )
        .when(dragging, |d| d.child(follow_pointer(cx)))
        .into_any_element()
}

/// While the edge is dragged: follows the pointer wherever it goes.
fn follow_pointer(cx: &Context<ServerShell>) -> impl IntoElement + use<> {
    let me = cx.entity().downgrade();
    canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let (moving, ending) = (me.clone(), me.clone());
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let down = ev.pressed_button == Some(MouseButton::Left);
                    moving
                        .update(cx, |s, cx| s.drag_edge(ev.position.x, down, cx))
                        .ok();
                }
            });
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                    ending.update(cx, |s, cx| s.end_edge(cx)).ok();
                }
            });
        },
    )
    .absolute()
    .size_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chat_leaves_room_for_the_call_or_goes_below() {
        assert_eq!(chat_width(320., 1000.), Some(320.));
        assert_eq!(chat_width(900., 1000.), Some(640.));
        assert_eq!(chat_width(10., 1000.), Some(240.));
        assert_eq!(chat_width(320., 599.), None);
    }
}
