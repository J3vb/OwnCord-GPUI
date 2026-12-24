//! The call view's two bars (UI-68): who is live, Stage or Grid, Chat and
//! View on top; the call's buttons below.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::settings::registry;
use owncord_client::types::{ScreenShareState, SoundShareState};
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::components::live_badge;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::voice::{extra_text, phase_text, tone_color, voice_buttons};
use owncord_ui::{Button, ButtonKind, Key, MenuItem, MenuSide, Text, Theme, UserText, pressable};
use owncord_viewmodel::{CallExtra, CallGrid, CallViewChoices, PanelPhase, WhyOff};

use crate::call_view::CallView;
use crate::popout::movable;
use crate::preview::{PreviewPlace, camera_arrow};
use crate::{CallActions, camera_on, set_choice};

/// Who shares a screen, in words.
pub fn live_line(grid: &CallGrid) -> Option<SharedString> {
    let (me, others) = grid.sharing();
    let first = others.first();
    let name = |n: &str| {
        if n.is_empty() {
            Text::new(Key::VoiceUnknownMember).resolve()
        } else {
            UserText::new(n.to_owned()).0
        }
    };
    let text = match (first, others.len()) {
        (None, _) if me => Text::new(Key::CallSharingMe),
        (None, _) => return None,
        (Some(p), 1) => Text::new(Key::CallSharingOne).arg("name", name(&p.name)),
        (Some(p), n) => Text::new(Key::CallSharingMore)
            .arg("name", name(&p.name))
            .arg("count", (n - 1).to_string()),
    };
    Some(text.resolve())
}

/// The View menu's rows: each choice, ticked while it is on.
pub fn view_items(choices: CallViewChoices, actions: &Rc<dyn CallActions>) -> Vec<MenuItem> {
    [
        (Key::CallViewPeople, registry::CALL_PEOPLE, choices.people),
        (
            Key::CallViewSelf,
            registry::CALL_SELF_CAMERA,
            choices.self_camera,
        ),
        (Key::CallViewStrip, registry::CALL_STRIP, choices.strip),
    ]
    .into_iter()
    .map(|(label, key, on)| {
        let actions = Rc::clone(actions);
        MenuItem::new(Text::new(label), move |_, _| set_choice(&actions, key, !on)).checked(on)
    })
    .collect()
}

/// How a button of the call bar looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Plain,
    /// The microphone or the sound is off.
    Off,
    /// The camera is on.
    On,
    /// The people are shown.
    Shown,
    Leave,
}

/// Narrower than this the call's bars show icons only.
const COMPACT: f32 = 480.;
/// The height of the call's buttons with the space around them.
pub(crate) const DOCK: f32 = 72.;
/// What the People button takes with its name and gap.
const PEOPLE_BUTTON: f32 = 72.;

/// One button of the call bar: its icon and, with room, its name below.
fn dock_button(
    id: &'static str,
    glyph: IconName,
    label: Key,
    hint: Key,
    look: Look,
    compact: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = Theme::of(cx);
    let c = t.colors;
    let (bg, over, fg, edge): (Hsla, Hsla, Hsla, Hsla) = match look {
        Look::Plain => (c.bg_input, c.bg_active, c.text_normal, c.border),
        Look::Off => (c.bg_input, c.bg_active, c.text_danger, c.border),
        Look::Shown => (c.bg_active, c.bg_active, c.header_primary, c.border_strong),
        Look::On => (c.accent, c.accent_hover, c.on_accent, c.accent),
        Look::Leave => (c.danger_fill, c.danger_fill_hover, c.on_fill, c.danger_fill),
    };
    pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .flex_none()
        .w(px(if compact { 42. } else { 64. }))
        .h(px(46.))
        .rounded(t.radius.sm)
        .bg(bg)
        .border_1()
        .border_color(edge)
        .text_color(fg)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(3.))
        .cursor_pointer()
        .hover(move |s| s.bg(over))
        .tooltip(tooltip(Text::new(hint).resolve()))
        .child(icon(glyph).size(px(18.)))
        .when(!compact, |d| {
            d.child(
                div()
                    // The button has a fixed size.
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(Text::new(label).resolve()),
            )
        })
}

impl CallView {
    /// Whether the bars have little room.
    fn compact(&self, cx: &App) -> bool {
        let width = self.width();
        let people = if self.strip_works(cx) {
            PEOPLE_BUTTON
        } else {
            0.
        };
        width > 0. && width < COMPACT + people
    }

    /// Who is live on the left; Stage or Grid, Chat and View on the right.
    pub(crate) fn top_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let grid = self.grid(cx);
        let line = live_line(grid);
        let compact = self.compact(cx);
        let video = grid.videos().next().is_some();
        let choices = grid.choices();
        let chat = grid
            .place()
            .is_some_and(|(s, ch)| self.models.read(cx).voice_chat_on(s, ch, cx));
        let modes = video.then(|| self.modes(cx));
        let (chat_actions, view_actions) = (Rc::clone(&self.actions), Rc::clone(&self.actions));
        let models = self.models.clone();
        let windowed = self.at == PreviewPlace::CallWindow;
        let chat = chat && !windowed;
        let bar = div()
            .id("call-top-bar")
            .debug_selector(|| "call-top-bar".into())
            .flex_none()
            .h(px(44.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .when_some(line, |d, line| {
                        d.child(live_badge(cx)).child(
                            div()
                                .debug_selector(|| "call-live-line".into())
                                .min_w_0()
                                .truncate()
                                .child(line),
                        )
                    }),
            )
            .children(modes)
            .when(chat, |d| {
                d.child(
                    toggle(
                        "call-chat",
                        IconName::MessageSquare,
                        Key::CallChat,
                        Key::CallChat,
                        choices.chat,
                        compact,
                        cx,
                    )
                    .on_click(move |_, _, _| {
                        set_choice(&chat_actions, registry::CALL_CHAT, !choices.chat);
                    }),
                )
            })
            .child(
                div().debug_selector(|| "call-view-menu".into()).child(
                    Button::new(
                        "call-view-menu",
                        ButtonKind::Secondary,
                        Text::new(Key::CallView),
                    )
                    .small()
                    .caret()
                    .with_menu_at(
                        MenuSide::BelowEnd,
                        move |cx| {
                            let choices = models.read(cx).call_grid.read(cx).choices();
                            view_items(choices, &view_actions)
                        },
                        |_, _, _| {},
                    ),
                ),
            )
            .child(self.out_button(windowed, compact, cx));
        if windowed {
            // The window has no title bar: this one moves it.
            return movable(bar, &self.actions, &self.press)
                .child(self.close_button(cx))
                .into_any_element();
        }
        bar.into_any_element()
    }

    /// Moves the call to a window of its own, or back.
    fn out_button(
        &self,
        windowed: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (id, glyph, label) = if windowed {
            (
                "call-bring-back",
                IconName::PictureInPicture2,
                Key::CallBringBackAll,
            )
        } else {
            ("call-pop-out", IconName::ExternalLink, Key::CallPopOutAll)
        };
        toggle(id, glyph, label, label, true, compact, cx)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                let (models, actions) = (this.models.clone(), Rc::clone(&this.actions));
                // This view's window may close with it.
                cx.defer(move |cx| {
                    if windowed {
                        actions.show_main_window(cx);
                    }
                    models.update(cx, |m, cx| m.pop_out_call(!windowed, cx));
                });
            }))
    }

    /// Closes the call's own window, which brings the call back.
    fn close_button(&self, _cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .debug_selector(|| "call-window-close".into())
            .top_bar_control()
            .child(
                Button::icon(
                    "call-window-close",
                    IconName::X,
                    Text::new(Key::CallCloseWindow),
                )
                .small()
                .on_click(|window, _| window.remove_window()),
            )
    }

    /// Stage or Grid: the one in use is marked.
    fn modes(&self, cx: &mut Context<Self>) -> AnyElement {
        let compact = self.compact(cx);
        let grid = self.grid(cx);
        let staged = grid.stage().is_some();
        let candidate = grid.stage_candidate();
        let blocked = !staged && candidate.is_none();
        div()
            .flex_none()
            .flex()
            .child(
                toggle(
                    "call-stage",
                    IconName::Maximize,
                    Key::CallStage,
                    if blocked {
                        Key::CallStageHint
                    } else {
                        Key::CallStage
                    },
                    staged,
                    compact,
                    cx,
                )
                .when(staged, |d| d.child(in_use(cx)))
                .when(blocked, |d| d.opacity(0.5).cursor_default())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !staged && candidate.is_some() {
                        this.with_grid(cx, |g| g.set_stage(candidate));
                    }
                })),
            )
            .child(
                toggle(
                    "call-grid",
                    IconName::LayoutGrid,
                    Key::CallGrid,
                    Key::CallGrid,
                    !staged,
                    compact,
                    cx,
                )
                .when(!staged, |d| d.child(in_use(cx)))
                .on_click(cx.listener(|this, _, _, cx| this.with_grid(cx, |g| g.set_stage(None)))),
            )
            .into_any_element()
    }

    /// The call's buttons.
    pub(crate) fn dock(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let voice = self.models.read(cx).voice.read(cx);
        let (controls, moderation) = (voice.controls(), voice.moderation());
        let panel = voice.panel(Instant::now());
        let secured = panel.is_some_and(|p| p.secured);
        // Anything but connected is said, as the voice panel does.
        let trouble = panel
            .map(|p| p.phase)
            .filter(|p| *p != PanelPhase::Connected);
        let channel = voice.channel_name();
        let people = self.grid(cx).people().len();
        let strip = self.grid(cx).choices().strip;
        let strip_works = self.strip_works(cx);
        let camera = camera_on(&self.models, cx);
        let sharing = voice.screen() != ScreenShareState::Off;
        let playing = voice.music() != SoundShareState::Off;
        let [no_camera, no_screen, no_music] = CallExtra::ALL.map(|what| voice.why_off(what));
        let compact = self.compact(cx);

        let buttons = voice_buttons(voice);
        let mic_look = if buttons.mic.icon == IconName::MicOff {
            Look::Off
        } else {
            Look::Plain
        };
        let mic_word = if moderation.muted || controls.muted() {
            Key::Unmute
        } else {
            Key::Mute
        };
        let ears_look = if buttons.deafen.icon == IconName::HeadphoneOff {
            Look::Off
        } else {
            Look::Plain
        };
        let ears_word = if moderation.deafened || controls.deafened() {
            Key::Undeafen
        } else {
            Key::Deafen
        };
        let line = {
            let text = Text::new(Key::CallLine)
                .arg("channel", channel.as_deref().unwrap_or_default().to_owned())
                .arg("count", people.to_string())
                .resolve();
            if secured {
                SharedString::from(format!(
                    "{text} \u{00b7} {}",
                    Text::new(Key::VoiceSecured).resolve()
                ))
            } else {
                text
            }
        };
        let gap = if compact { t.space.s1 } else { t.space.s2 };
        div()
            .debug_selector(|| "call-dock".into())
            .flex_none()
            .h(px(62.))
            .mx(px(10.))
            .mt(t.space.s2)
            .mb(px(10.))
            .px(gap)
            .flex()
            .items_center()
            .gap(gap)
            .rounded(t.radius.sm)
            .bg(c.bg_tertiary)
            .border_1()
            .border_color(c.border)
            .child(
                dock_button(
                    "call-mute",
                    buttons.mic.icon,
                    mic_word,
                    buttons.mic.label,
                    mic_look,
                    compact,
                    cx,
                )
                .when(buttons.mic.disabled, |d| d.opacity(0.5).cursor_default())
                .on_click(cx.listener(|this, _, _, cx| this.press_mute(cx))),
            )
            .child(
                dock_button(
                    "call-deafen",
                    buttons.deafen.icon,
                    ears_word,
                    buttons.deafen.label,
                    ears_look,
                    compact,
                    cx,
                )
                .when(buttons.deafen.disabled, |d| d.opacity(0.5).cursor_default())
                .on_click(cx.listener(|this, _, _, cx| this.press_deafen(cx))),
            )
            .child(div().w(px(1.)).h(px(30.)).bg(c.border))
            .child(self.camera_button(camera, no_camera, cx))
            .children(
                (self.actions.can_share_screens())
                    .then(|| self.share_button(sharing, no_screen, cx)),
            )
            .child(self.music_button(playing, no_music, cx))
            .when(strip_works, |d| {
                let actions = Rc::clone(&self.actions);
                d.child(
                    dock_button(
                        "call-people",
                        IconName::Users,
                        Key::CallPeople,
                        Key::CallViewStrip,
                        if strip { Look::Shown } else { Look::Plain },
                        compact,
                        cx,
                    )
                    .on_click(move |_, _, _| {
                        set_choice(&actions, registry::CALL_STRIP, !strip);
                    }),
                )
            })
            .child(
                div()
                    .debug_selector(|| "call-line".into())
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .gap(t.space.s2)
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    // The state of the call keeps its room for longer.
                    .child(div().flex_shrink(20.).min_w_0().truncate().child(line))
                    .children(trouble.map(|phase| {
                        let (key, tone) = phase_text(phase);
                        div()
                            .debug_selector(|| "call-phase".into())
                            .min_w_0()
                            .truncate()
                            .text_color(tone_color(tone, cx))
                            .child(Text::new(key).resolve())
                    })),
            )
            .child(
                dock_button(
                    "call-leave",
                    IconName::PhoneOff,
                    Key::CallLeaveShort,
                    Key::VoiceLeave,
                    Look::Leave,
                    compact,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.press_leave(cx))),
            )
            .into_any_element()
    }

    /// The camera button; its arrow lists the cameras.
    fn camera_button(&self, on: bool, off: Option<WhyOff>, cx: &mut Context<Self>) -> AnyElement {
        let hint = extra_text(CallExtra::Camera, on, off);
        let look = if on { Look::On } else { Look::Plain };
        div()
            .flex_none()
            .relative()
            .when(off.is_some(), |d| d.opacity(0.5))
            .child(
                dock_button(
                    "call-camera",
                    IconName::Video,
                    Key::CallCamera,
                    hint,
                    look,
                    self.compact(cx),
                    cx,
                )
                .when(off.is_some(), |d| d.cursor_default())
                .on_click(cx.listener(|this, _, _, cx| this.press_camera(cx))),
            )
            .child(
                div()
                    .absolute()
                    .top(px(1.))
                    .right(px(1.))
                    .child(camera_arrow(&self.preview)),
            )
            .into_any_element()
    }

    /// The share button: the picker, or the card of what is shared.
    fn share_button(&self, on: bool, off: Option<WhyOff>, cx: &mut Context<Self>) -> AnyElement {
        let hint = extra_text(CallExtra::Screen, on, off);
        let look = if on { Look::On } else { Look::Plain };
        dock_button(
            "call-screen",
            IconName::Monitor,
            Key::CallScreen,
            hint,
            look,
            self.compact(cx),
            cx,
        )
        .when(off.is_some(), |d| d.opacity(0.5).cursor_default())
        .on_click(cx.listener(|this, _, window, cx| this.press_share(window, cx)))
        .into_any_element()
    }

    /// The music button: the picker, or the end of what is shared.
    fn music_button(&self, on: bool, off: Option<WhyOff>, cx: &mut Context<Self>) -> AnyElement {
        let hint = extra_text(CallExtra::Music, on, off);
        let look = if on { Look::On } else { Look::Plain };
        dock_button(
            "call-music",
            IconName::Music,
            Key::CallMusic,
            hint,
            look,
            self.compact(cx),
            cx,
        )
        .when(off.is_some(), |d| d.opacity(0.5).cursor_default())
        .on_click(cx.listener(|this, _, window, cx| this.press_music(window, cx)))
        .into_any_element()
    }

    pub(crate) fn press_mute(&self, cx: &mut App) {
        let models = self.models.clone();
        let controls = models.update(cx, |m, cx| m.toggle_mute(Instant::now(), cx));
        for control in controls {
            self.actions.set_voice_control(control, cx);
        }
    }

    pub(crate) fn press_deafen(&self, cx: &mut App) {
        let models = self.models.clone();
        let controls = models.update(cx, |m, cx| m.toggle_deafen(Instant::now(), cx));
        for control in controls {
            self.actions.set_voice_control(control, cx);
        }
    }

    pub(crate) fn press_camera(&self, cx: &mut App) {
        self.preview.update(cx, |p, cx| p.press(self.at, cx));
    }

    pub(crate) fn press_share(&self, window: &mut Window, cx: &mut App) {
        self.shares.update(cx, |s, cx| s.press(self.at, window, cx));
    }

    pub(crate) fn press_music(&self, window: &mut Window, cx: &mut App) {
        self.music.update(cx, |m, cx| m.press(window, cx));
    }

    pub(crate) fn press_leave(&self, cx: &mut App) {
        let place = self.models.read(cx).voice.read(cx).place();
        if let Some((session, _)) = place {
            self.actions.leave(session, cx);
        }
    }
}

/// The accent line under the mode in use.
pub(crate) fn in_use(cx: &App) -> impl IntoElement + use<> {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(2.))
        .bg(Theme::of(cx).colors.accent)
}

/// A bordered button of the top bar that is on or off.
fn toggle(
    id: &'static str,
    glyph: IconName,
    label: Key,
    hint: Key,
    on: bool,
    compact: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = Theme::of(cx);
    let c = t.colors;
    pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .relative()
        .overflow_hidden()
        .flex_none()
        .h(px(26.))
        .px(px(9.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(if on { c.border_strong } else { c.border })
        .bg(if on { c.bg_active } else { c.bg_input })
        .text_size(t.text.sm)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(if on { c.header_primary } else { c.text_muted })
        .cursor_pointer()
        .hover(move |s| s.bg(c.bg_active))
        .child(icon(glyph).size(px(14.)))
        .tooltip(tooltip(Text::new(hint).resolve()))
        .when(!compact, |d| d.child(Text::new(label).resolve()))
}
