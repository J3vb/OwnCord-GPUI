//! Recording a voice message (UI-102): the microphone button of a message box
//! and the bar that takes the box's place while it records. Sent, the
//! recording is a message of its own; the text and files of the box stay.
//!
//! The recording belongs to the conversation it was started in: leaving that
//! closes the microphone and drops it. When the window closes, to the tray,
//! the recording ends and waits for the next one.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice-messages/{voiceComposer,voiceUploadRules}.ts`.

mod keyboard;

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Task, WeakEntity, Window, div, px, relative,
};
use owncord_client::recorder::{MicFault, Progress, Recorded, Recorder, refused_by};
use owncord_client::types::ReplyTo;
use owncord_client::uploads::UploadFailure;
use owncord_services::uploads::UploadDesk;
use owncord_services::{keep_recording, recording_input, take_recording};
use owncord_ui::kit::{ButtonKind, IconName, icon, tooltip};
use owncord_ui::{Button, ComposerEditor, Key, MessageList, Text, Theme};
use owncord_viewmodel::files::clip_time;
use owncord_viewmodel::{DraftKey, ViewModels};

use super::composer_ring::ComposerRing;
use super::posting::lock_reason;
use super::shell::ServerShell;
use super::upload_tray::{Pane, gate};

/// How often the bar follows the microphone: one level.
const TICK: Duration = Duration::from_millis(100);

/// A microphone that gives nothing but zeros for this long is switched off,
/// or the system keeps it from the app.
const SILENT: Duration = Duration::from_secs(3);

/// The bars drawn, the newest on the right.
const SHOWN: usize = 48;

enum Phase {
    Idle,
    /// The microphone opens; the box stays as it is.
    Opening(Recorder),
    Recording(Recorder),
    /// Recorded and not sent.
    Ready(Recorded),
}

/// The recording of one message box.
pub(crate) struct VoiceBar {
    models: Entity<ViewModels>,
    composer: ComposerEditor,
    ring: Entity<ComposerRing>,
    shell: WeakEntity<ServerShell>,
    pane: Pane,
    at: Option<DraftKey>,
    phase: Phase,
    length: Duration,
    levels: Vec<f32>,
    /// The line under the bars, and whether it is a problem.
    line: Option<(Text, bool)>,
    /// This server takes no such recording: only discarding is left.
    blocked: bool,
    focus: FocusHandle,
    /// What had the keyboard when the recording was started.
    from: Option<FocusHandle>,
    ticker: Option<Task<()>>,
}

impl VoiceBar {
    pub(super) fn new(
        models: Entity<ViewModels>,
        composer: ComposerEditor,
        ring: Entity<ComposerRing>,
        shell: WeakEntity<ServerShell>,
        pane: Pane,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(Self::keep).detach();
        Self {
            models,
            composer,
            ring,
            shell,
            pane,
            at: None,
            phase: Phase::Idle,
            length: Duration::ZERO,
            levels: Vec::new(),
            line: None,
            blocked: false,
            focus: cx.focus_handle(),
            from: None,
            ticker: None,
        }
    }

    /// Whether the bar is in the place of the box.
    pub(super) fn is_open(&self) -> bool {
        matches!(self.phase, Phase::Recording(_) | Phase::Ready(_))
    }

    /// The box writes to `at` now: a recording for another conversation is
    /// dropped.
    pub(super) fn show(&mut self, at: Option<DraftKey>, cx: &mut Context<Self>) {
        if self.at != at {
            self.at = at;
            self.reset(cx);
            if let Some(done) = at.and_then(|at| take_recording(at, cx)) {
                self.ready(done);
            }
        }
    }

    /// The window closes: what is not sent yet waits for the next one.
    fn keep(&mut self, cx: &mut App) {
        let done = match std::mem::replace(&mut self.phase, Phase::Idle) {
            Phase::Recording(r) => r.stop().ok().flatten(),
            Phase::Ready(done) => Some(done),
            Phase::Idle | Phase::Opening(_) => None,
        };
        if let Some((at, done)) = self.at.zip(done) {
            keep_recording(at, done, cx);
        }
    }

    /// The bar shows `done`, to send or to discard.
    fn ready(&mut self, done: Recorded) {
        self.length = done.length;
        self.levels = squeezed(&done.bars);
        self.phase = Phase::Ready(done);
    }

    /// Closes the microphone and forgets the recording.
    fn reset(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Idle;
        self.ticker = None;
        self.levels.clear();
        self.length = Duration::ZERO;
        self.line = None;
        self.blocked = false;
        cx.notify();
    }

    /// The bar goes; the box has the keyboard again.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let had_focus = self.focus.contains_focused(window, cx);
        self.reset(cx);
        if had_focus {
            self.composer.focus(window, cx);
        }
    }

    /// The bar goes, and the line above the box says why.
    fn fail(&mut self, why: Text, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        if let Some((at, desk)) = self.at.zip(UploadDesk::get(cx)) {
            desk.refuse(at, why, cx);
        }
    }

    /// Why nothing may be sent here now.
    fn refusal(&self, at: DraftKey, cx: &App) -> Option<Text> {
        lock_reason(&self.models, at.session, at.channel, cx)
            .or_else(|| (self.composer.is_locked()).then(|| Text::new(Key::PostNotAllowed)))
            .or_else(|| gate(&self.models, at, cx).refused.map(Text::new))
            .or_else(|| (self.ring.read(cx).is_slow(cx)).then(|| Text::new(Key::SendFailSlowMode)))
    }

    /// The microphone button.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(((at, desk), input)) = self
            .at
            .zip(UploadDesk::get(cx))
            .zip(recording_input(cx))
            .filter(|_| matches!(self.phase, Phase::Idle))
        else {
            return;
        };
        let policy = gate(&self.models, at, cx).policy;
        let why = (self.refusal(at, cx)).or_else(|| Some(refused_text(&refused_by(&policy)?)));
        if let Some(why) = why {
            return desk.refuse(at, why, cx);
        }
        desk.clear_notice(at, cx);
        self.from = window.focused(cx);
        self.phase = Phase::Opening(Recorder::start(&*input));
        self.ticker = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let more = this.update_in(cx, Self::follow);
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// Looks at the microphone; `false` once there is nothing to follow.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (opening, recorder) = match &mut self.phase {
            Phase::Opening(r) => (true, r),
            Phase::Recording(r) => (false, r),
            Phase::Idle | Phase::Ready(_) => return false,
        };
        let progress = recorder.progress(SHOWN);
        match progress {
            Progress::Opening => return true,
            Progress::Running { length, levels } => {
                let silent = length >= SILENT && levels.iter().all(|l| *l <= 0.);
                self.line = silent.then(|| (Text::new(Key::VoiceRecordSilent), false));
                self.length = length;
                self.levels = levels;
                if opening {
                    self.opened(window, cx);
                }
                cx.notify();
                return true;
            }
            Progress::Full => {
                if self.stop(window, cx) {
                    self.line = Some((Text::new(Key::VoiceRecordFull), false));
                }
            }
            Progress::Failed(why) => self.fail(fault_text(why), window, cx),
        }
        false
    }

    /// The microphone runs: the bar takes the box's place.
    fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Phase::Opening(r) = std::mem::replace(&mut self.phase, Phase::Idle) {
            self.phase = Phase::Recording(r);
            // Somebody who went on to write elsewhere meanwhile stays there.
            let now = window.focused(cx);
            if now.is_none() || now == self.from || self.composer.is_focused(window, cx) {
                window.focus(&self.focus, cx);
            }
        }
    }

    /// Ends the recording and keeps it; `false` when there is none to keep.
    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (Phase::Recording(r) | Phase::Opening(r)) =
            std::mem::replace(&mut self.phase, Phase::Idle)
        else {
            return false;
        };
        match r.stop() {
            Ok(Some(done)) => {
                self.ready(done);
                cx.notify();
                true
            }
            Ok(None) => {
                self.fail(Text::new(Key::VoiceRecordTooShort), window, cx);
                false
            }
            Err(why) => {
                self.fail(fault_text(why), window, cx);
                false
            }
        }
    }

    /// Drops the recording. Returns whether there was one.
    pub(super) fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let had = !matches!(self.phase, Phase::Idle);
        if had {
            self.close(window, cx);
        }
        had
    }

    /// Sends the recording, ending it first. What is refused stays.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((at, desk)) = self.at.zip(UploadDesk::get(cx)) else {
            return;
        };
        if self.blocked || (matches!(self.phase, Phase::Recording(_)) && !self.stop(window, cx)) {
            return;
        }
        let Phase::Ready(done) = &self.phase else {
            return;
        };
        let policy = gate(&self.models, at, cx).policy;
        if let Some(why) = self.refusal(at, cx) {
            self.line = Some((why, true));
        } else if let Some(why) = done.file.refused_by(&policy) {
            self.blocked = true;
            self.line = Some((refused_text(&why), true));
        } else {
            // A reply that is being written is used up, as for any message.
            let shown = (self.shell.upgrade()).and_then(|s| s.read(cx).shown(at.channel, cx));
            let reply = shown.as_ref().and_then(|p| {
                let replying = p.message_box.read(cx).replying()?;
                Some(ReplyTo {
                    id: replying.message,
                    ping: replying.ping,
                })
            });
            match desk
                .actions
                .send_file(at, done.file.clone(), &policy, reply)
            {
                Ok(taken) => {
                    // Not taken after all, it is among the files of the draft.
                    cx.background_executor().spawn(taken).detach();
                    self.close(window, cx);
                    if let Some(p) = shown {
                        p.message_box.update(cx, |b, cx| b.cancel_reply(cx));
                        p.list.update(cx, MessageList::scroll_to_end);
                    }
                }
                Err(_) => self.line = Some((Text::new(Key::VoiceRecordNotSent), true)),
            }
        }
        cx.notify();
    }
}

fn fault_text(why: MicFault) -> Text {
    Text::new(match why {
        MicFault::Missing => Key::VoiceRecordNoMicrophone,
        MicFault::Refused => Key::VoiceRecordRefused,
        MicFault::NotOpened => Key::VoiceRecordNotStarted,
        MicFault::Lost => Key::VoiceRecordLost,
        MicFault::Broken => Key::VoiceRecordBroken,
    })
}

fn refused_text(why: &UploadFailure) -> Text {
    match why {
        UploadFailure::BlockedType { extension } => {
            Text::new(Key::VoiceRecordTypeRefused).arg("ext", extension.clone())
        }
        _ => Text::new(Key::VoiceRecordTooLarge),
    }
}

/// `bars` as [`SHOWN`] of them, each the loudest of those it stands for.
fn squeezed(bars: &[f32]) -> Vec<f32> {
    (0..SHOWN)
        .map(|i| {
            let (from, to) = (i * bars.len() / SHOWN, (i + 1) * bars.len() / SHOWN);
            let slice = bars.get(from..to.max(from + 1)).unwrap_or_default();
            slice.iter().fold(0_f32, |top, v| top.max(*v))
        })
        .collect()
}

/// A control at an end of the bar.
fn control(name: String, glyph: IconName, label: Key, cx: &App) -> Stateful<Div> {
    let c = Theme::of(cx).colors;
    let selector = name.clone();
    div()
        .id(SharedString::from(name))
        .debug_selector(move || selector.clone())
        .flex_none()
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(Theme::of(cx).radius.sm)
        .cursor_pointer()
        .hover(move |s| s.bg(c.bg_hover))
        .tooltip(tooltip(Text::new(label).resolve()))
        .child(icon(glyph).size(px(18.)))
}

impl VoiceBar {
    /// The microphone button of the box; `None` where nothing can record.
    pub(super) fn button(me: &Entity<Self>, cx: &App) -> Option<AnyElement> {
        let this = me.read(cx);
        if recording_input(cx).is_none() || UploadDesk::get(cx).is_none() {
            return None;
        }
        let name = this.name("voice-record");
        let (id, me) = (SharedString::from(name.clone()), me.clone());
        let button = Button::icon(id, IconName::Mic, Text::new(Key::VoiceRecord))
            .small()
            .loading(matches!(this.phase, Phase::Opening(_)))
            .on_click(move |window, cx| me.update(cx, |b, cx| b.start(window, cx)));
        // A press leaves the focus in the message box.
        let el = div()
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .debug_selector(move || name.clone())
            .child(button);
        Some(el.into_any_element())
    }

    fn name(&self, part: &str) -> String {
        format!("{}{part}", self.pane.prefix())
    }

    /// The red dot; it breathes while the microphone runs.
    fn dot(&self, cx: &App) -> Div {
        let c = Theme::of(cx).colors;
        let recording = matches!(self.phase, Phase::Recording(_));
        let faded = recording && !cx.reduce_motion() && self.length.as_millis() / 600 % 2 == 1;
        div()
            .flex_none()
            .size(px(10.))
            .rounded_full()
            .bg(if recording { c.red } else { c.text_muted })
            .when(faded, |d| d.opacity(0.35))
    }

    fn bars(&self, cx: &App) -> impl Iterator<Item = Div> + use<> {
        let color = Theme::of(cx).colors.accent_text;
        let levels = self.levels.clone();
        (0..SHOWN).map(move |i| {
            let level = levels.get(i).copied().unwrap_or(0.).clamp(0., 1.);
            div()
                .flex_1()
                .min_w(px(1.))
                .max_w(px(4.))
                .h(relative(0.1 + level * 0.9))
                .rounded(px(2.))
                .bg(color)
        })
    }
}

impl Render for VoiceBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let name = self.name("voice-bar");
        let time = self.name("voice-bar-time");
        let retry = !self.blocked && matches!(self.line, Some((_, true)));
        let me = cx.entity().downgrade();
        let send = if retry {
            let name = self.name("voice-bar-send");
            div()
                .debug_selector(move || name.clone())
                .child(
                    Button::new(
                        SharedString::from(self.name("voice-bar-retry")),
                        ButtonKind::Secondary,
                        Text::new(Key::UploadRetry),
                    )
                    .small()
                    .on_click(move |window, cx| {
                        drop(me.update(cx, |b, cx| b.submit(window, cx)));
                    }),
                )
                .into_any_element()
        } else {
            control(
                self.name("voice-bar-send"),
                IconName::SendHorizontal,
                Key::VoiceRecordSend,
                cx,
            )
            .text_color(c.accent_text)
            .when(self.blocked, |d| d.opacity(0.5).cursor_default())
            .on_click(cx.listener(|b, _, window, cx| b.submit(window, cx)))
            .into_any_element()
        };
        let line = self.line.as_ref().map(|(text, problem)| {
            let name = self.name("voice-bar-line");
            div()
                .debug_selector(move || name.clone())
                .px(t.space.s2)
                .pb(t.space.s1)
                .text_size(t.text.sm)
                .text_color(if *problem {
                    c.text_danger
                } else {
                    c.text_muted
                })
                .child(text.resolve())
        });
        div()
            .debug_selector(move || name.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .w_full()
            .flex()
            .flex_col()
            .p(px(4.))
            .rounded(t.radius.md)
            .border_1()
            .border_color(c.border_control)
            .bg(c.bg_input)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .h(px(28.))
                    .child(
                        control(
                            self.name("voice-bar-discard"),
                            IconName::Trash,
                            Key::VoiceRecordDiscard,
                            cx,
                        )
                        .text_color(c.text_muted)
                        .on_click(cx.listener(|b, _, window, cx| {
                            b.discard(window, cx);
                        })),
                    )
                    .child(self.dot(cx))
                    .child(
                        div()
                            .debug_selector(move || time.clone())
                            .min_w(px(28.))
                            .text_color(c.text_normal)
                            .child(SharedString::from(clip_time(self.length))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .children(self.bars(cx)),
                    )
                    .child(send),
            )
            .children(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_recording_shows_its_loudest_moments() {
        let mut bars = vec![0.1; 64];
        bars[63] = 1.;
        bars[20] = 0.7;
        let shown = squeezed(&bars);
        assert_eq!(shown.len(), SHOWN);
        assert_eq!(shown[47], 1.);
        assert_eq!(shown.iter().filter(|l| **l == 0.7).count(), 1);
    }
}
