//! The call in the main pane (UI-68, UI-69): the call view another feature
//! draws, the chat of the voice channel in a column on its right, and the
//! edge between them, which drags. A pane too narrow for both has the chat
//! below the call.

use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, Context, Entity, EntityId, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Size, Styled as _, Subscription, Window, canvas, div, px, relative,
};
use owncord_client::types::{ChannelId, SessionId, UserId};
use owncord_ui::{CardButton, Key, Theme, ThemeTokens};
use owncord_viewmodel::{CallViewChoices, VoiceParticipant};

use super::call_card::may_join;
use super::column_edge::{ColumnEdge, Side};
use super::shell::{Fold, ServerShell};
use super::voice::CallButtons;
use super::voice_gate::join_lock;

/// The least width of the chat beside the call.
const CHAT_MIN: f32 = 280.;
/// The most it takes there.
const CHAT_MAX: f32 = 640.;
/// A pane narrower than this has the chat below the call.
const STACK_BELOW: f32 = 720.;
/// The least the call keeps beside it.
const CALL_MIN: f32 = 360.;
/// The chat's share of the height when it is below the call.
const CHAT_BELOW: f32 = 0.5;
/// The edge between the call and its chat.
const EDGE: Side = Side {
    id: "call-chat-edge",
    label: Key::CallChatResize,
    edge: |shell| shell.call.as_mut().map(|c| &mut c.edge),
    keep: ServerShell::keep_chat_width,
};

/// Builds a view, once per window.
pub type BuildView = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;
/// Builds the volumes of what one person shares.
pub type BuildVolumes = Rc<dyn Fn(SessionId, UserId, &mut Window, &mut App) -> AnyView>;
/// Keeps a length in pixels.
pub type KeepLength = Rc<dyn Fn(u32, &mut App)>;
/// Keeps a choice.
pub type KeepChoice = Rc<dyn Fn(bool, &mut App)>;
/// A button's handler.
pub type Press = Rc<dyn Fn(&mut Window, &mut App)>;

/// The parts of a call another feature draws in the shell.
#[derive(Clone)]
pub struct CallParts {
    /// The call view, in the main pane.
    pub view: BuildView,
    /// Its tiles alone, in the panel of a DM's call.
    pub tiles: BuildView,
    /// The camera preview, above the voice panel; it draws nothing while it
    /// is closed.
    pub preview: BuildView,
    /// The voice panel's camera button.
    pub camera: Press,
    /// The voice panel's share button; `None` where no screen can be shared.
    pub screen: Option<Press>,
    /// That button, for the card above it.
    pub share_button: Entity<CardButton>,
    /// The voice panel's music button.
    pub music: Press,
    /// Whose music the user listens to, in the voice panel; it draws nothing
    /// while they listen to nobody.
    pub listening: BuildView,
    /// The voice panel's switch of strong noise suppression.
    pub noise: BuildView,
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
    pub keep_width: KeepLength,
    /// The user showed or hid the chat beside the call.
    pub keep_chat: KeepChoice,
    /// The user dragged the panel of a DM's call to another height; 0 is its
    /// own again.
    pub keep_dm_height: KeepLength,
}

/// The built parts of one shell.
pub(crate) struct CallSlots {
    parts: CallParts,
    view: Option<AnyView>,
    tiles: Option<AnyView>,
    preview: AnyView,
    picker: AnyView,
    mini: AnyView,
    /// The space for the call and its chat at the last frame.
    room: Rc<std::cell::Cell<Size<Pixels>>>,
    edge: ColumnEdge,
    /// The call was in the main pane at the last frame.
    shown: bool,
    _grid: Subscription,
}

/// The chat's width beside a call in a pane `room` wide, or `None` when it
/// goes below.
fn chat_width(want: f32, room: f32) -> Option<f32> {
    (room >= STACK_BELOW).then(|| want.clamp(CHAT_MIN, chat_most(room)))
}

/// The most the chat takes beside a call in a pane `room` wide.
fn chat_most(room: f32) -> f32 {
    CHAT_MAX.min(room - CALL_MIN)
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
            screen: parts.screen.clone(),
            share_button: parts.share_button.clone(),
            music: Rc::clone(&parts.music),
            listening: (parts.listening)(window, cx),
            noise: (parts.noise)(window, cx),
        };
        for held in [&self.voice_panel, &self.voice_strip] {
            held.update(cx, |p, cx| p.set_call_buttons(calls.clone(), cx));
        }
        let grid = self.models.read(cx).call_grid.clone();
        self.call = Some(CallSlots {
            preview: (parts.preview)(window, cx),
            picker: (parts.picker)(window, cx),
            mini: (parts.mini)(window, cx),
            parts,
            view: None,
            tiles: None,
            room: Rc::default(),
            edge: ColumnEdge::new(cx),
            shown: false,
            // It opens and closes, or goes to a window of its own.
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

    /// Which view the preview is.
    pub(super) fn preview_id(&self) -> Option<EntityId> {
        self.call.as_ref().map(|c| c.preview.entity_id())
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

    /// The tiles for the panel of a DM's call.
    pub(crate) fn call_tiles(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        let slots = self.call.as_mut()?;
        if slots.tiles.is_none() {
            slots.tiles = Some((slots.parts.tiles)(window, cx));
        }
        slots.tiles.clone()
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
        let joins =
            may_join(m, session, channel, cx) && join_lock(m, session, channel, cx).is_none();
        self.click_voice_channel(channel, cx);
        if joins {
            let voice = models.read(cx).voice.clone();
            voice.update(cx, |v, _| v.watch_next(Some((session, channel, user))));
        }
    }

    fn wanted_width(&self, cx: &App) -> f32 {
        #[expect(clippy::cast_precision_loss, reason = "a width on the screen")]
        let kept = self.models.read(cx).call_grid.read(cx).choices().chat_width as f32;
        let live = self.call.as_ref().and_then(|c| c.edge.live());
        live.unwrap_or(kept)
    }

    /// The height of the panel of a DM's call: at once in the view, then in
    /// the settings. 0 is its own.
    pub(super) fn keep_dm_height(&mut self, dm_height: u32, cx: &mut App) {
        let models = self.models.clone();
        let choices = CallViewChoices {
            dm_height,
            ..models.read(cx).call_grid.read(cx).choices()
        };
        models.update(cx, |m, cx| m.set_call_choices(choices, cx));
        if let Some(slots) = &self.call {
            let keep = Rc::clone(&slots.parts.keep_dm_height);
            keep(dm_height, cx);
        }
    }

    /// Shows or hides the chat beside the call: at once in the view, then in
    /// the settings.
    pub(super) fn keep_call_chat(&mut self, chat: bool, cx: &mut App) {
        let models = self.models.clone();
        let choices = models.read(cx).call_grid.read(cx).choices();
        models.update(cx, |m, cx| {
            m.set_call_choices(CallViewChoices { chat, ..choices }, cx);
        });
        if let Some(slots) = &self.call {
            let keep = Rc::clone(&slots.parts.keep_chat);
            keep(chat, cx);
        }
    }

    /// Keeps the chat's width at once in the view, then in the settings.
    fn keep_chat_width(&mut self, width: Option<u32>, cx: &mut Context<Self>) {
        let width = width.unwrap_or(CallViewChoices::default().chat_width);
        let models = self.models.clone();
        let choices = models.read(cx).call_grid.read(cx).choices();
        models.update(cx, |m, cx| {
            m.set_call_choices(
                CallViewChoices {
                    chat_width: width,
                    ..choices
                },
                cx,
            );
        });
        if let Some(slots) = &self.call {
            let keep = Rc::clone(&slots.parts.keep_width);
            keep(width, cx);
        }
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
    let edge = EDGE
        .handle(&slots.edge, width, (CHAT_MIN, chat_most(room)), cx)
        .flex_none()
        .h_full()
        .border_l_1()
        .border_color(c.border);
    pane.child(call)
        .child(edge)
        .child(
            chat.debug_selector(|| "call-chat-beside".into())
                .flex_none()
                .h_full()
                .w(px(width)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chat_leaves_room_for_the_call_or_goes_below() {
        assert_eq!(chat_width(360., 1100.), Some(360.));
        assert_eq!(chat_width(900., 1100.), Some(640.));
        assert_eq!(chat_width(640., 900.), Some(540.));
        assert_eq!(chat_width(10., 1100.), Some(280.));
        assert_eq!(chat_width(360., 719.), None);
    }
}
