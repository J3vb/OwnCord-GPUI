//! The microphone part of Voice & video (UI-60): when the microphone opens (when the user speaks, or while the push-to-talk key is down),
//! over a live bar of what it hears, and what is done to its sound.
//!
//! The bar is the voice gate's own view: the level it compares, where it
//! opens and whether it is open now, in a call or not. The microphone is
//! watched only while this part shows; a muted call keeps it closed. The
//! scale is the current client's (J3vb/OwnCord
//! `Client/src/lib/voice/gateScale.ts`, AGPL-3.0): -70 to -10 dBFS.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Pixels, Styled as _, Subscription, Task, WeakEntity, Window, canvas, div,
    prelude::FluentBuilder as _, px, relative,
};
use owncord_client::SettingValue;
use owncord_client::platform::global_keys::KeyCode;
use owncord_client::settings::registry;
use owncord_ui::voice::mic_closed;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::ViewModels;

use crate::controls::{SetSwitch, on_off};
use crate::mic_test::{MicMeter, TestState};
use crate::pages::{self, SetSegment, Setting, section, segments, segments_control};
use crate::voice_buffer::VoiceBuffer;
use crate::{KeysNow, SettingsActions};

pub(crate) const INPUT_MODE: Setting = Setting::new(registry::INPUT_MODE, Key::MicInputMode);
pub(crate) const AUTOMATIC: Setting =
    Setting::new(registry::AUTO_SENSITIVITY, Key::MicAutoSensitivity);
pub(crate) const SENSITIVITY: Setting =
    Setting::new(registry::SENSITIVITY, Key::MicSensitivityHeading);
pub(crate) const NOISE: Setting = Setting::noted(
    registry::NOISE_SUPPRESSION,
    Key::MicNoise,
    Key::MicNoiseDesc,
);
pub(crate) const SOFT_SPEECH: Setting = Setting::noted(
    registry::SOFT_SPEECH,
    Key::MicSoftSpeech,
    Key::MicSoftSpeechDesc,
);
pub(crate) const ECHO: Setting =
    Setting::noted(registry::ECHO_CANCELLATION, Key::MicEcho, Key::MicEchoDesc);
pub(crate) const GAIN: Setting =
    Setting::noted(registry::AUTO_GAIN, Key::MicAutoGain, Key::MicAutoGainDesc);

/// How often the bar reads the level.
const TICK: Duration = Duration::from_millis(50);
/// How far the bar falls per tick, in percent of its width.
const FALL: f32 = 6.0;
/// Ticks without a level before the bar says why it is empty.
const QUIET_TICKS: u8 = 20;
/// The bar's ends, in dBFS.
const BOTTOM_DB: f32 = -70.0;
const TOP_DB: f32 = -10.0;

/// Where `db` is on the bar, 0 to 100.
fn percent_of(db: f32) -> f32 {
    ((db - BOTTOM_DB) / (TOP_DB - BOTTOM_DB) * 100.0).clamp(0.0, 100.0)
}

/// The level at `percent` of the bar, in dBFS.
fn db_at(percent: f32) -> f32 {
    BOTTOM_DB + percent / 100.0 * (TOP_DB - BOTTOM_DB)
}

/// How much the microphone's noise is suppressed: one choice over two
/// settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Noise {
    Off,
    Normal,
    Strong,
}

impl Noise {
    const ALL: [Self; 3] = [Self::Off, Self::Normal, Self::Strong];

    fn of(suppression: bool, enhanced: bool) -> Self {
        match (suppression, enhanced) {
            (false, _) => Self::Off,
            (true, false) => Self::Normal,
            (true, true) => Self::Strong,
        }
    }
}

/// What opens the microphone, as the bar draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opens {
    Automatic,
    /// At the user's own level.
    Manual,
    /// The push-to-talk key, whatever the level.
    Key,
}

/// What the bar shows, in whole percents: it is drawn again only when this
/// changes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Bar {
    level: u8,
    /// Where the gate opens; `None` when everything is sent.
    threshold: Option<u8>,
    open: bool,
    /// No level for a while.
    quiet: bool,
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=100"
)]
fn whole(percent: f32) -> u8 {
    percent.round().clamp(0.0, 100.0) as u8
}

/// The two sections and their bar.
pub struct MicrophoneSettings {
    pub(crate) models: gpui::Entity<ViewModels>,
    pub(crate) actions: Rc<dyn SettingsActions>,
    /// Whether the push-to-talk key can be seen; `None` where there are no
    /// voice keys.
    keys: Option<Entity<KeysNow>>,
    meter: Option<Box<dyn MicMeter>>,
    pub(crate) test: TestState,
    buffer: VoiceBuffer,
    bar: Bar,
    /// The bar's length now, falling after a peak.
    shown: f32,
    quiet: u8,
    /// Where the bar was drawn, for the handle's drag.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
    handle: FocusHandle,
    input_focus: [FocusHandle; 2],
    noise_focus: [FocusHandle; 3],
    _tick: Task<()>,
    _keys: Option<Subscription>,
}

impl MicrophoneSettings {
    pub(crate) fn new(
        models: gpui::Entity<ViewModels>,
        actions: Rc<dyn SettingsActions>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tick = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, Self::tick).is_err() {
                    return;
                }
            }
        });
        fn stops<const N: usize>(cx: &App) -> [FocusHandle; N] {
            std::array::from_fn(|_| cx.focus_handle().tab_stop(true))
        }
        let keys = actions.voice_keys(cx).map(|keys| {
            keys.show_level(true, cx);
            let now = keys.now();
            cx.on_release(move |_, cx| keys.show_level(false, cx))
                .detach();
            now
        });
        Self {
            _keys: (keys.as_ref()).map(|k| cx.observe(k, |_, _, cx| cx.notify())),
            keys,
            meter: actions.watch_microphone(),
            test: TestState::default(),
            buffer: VoiceBuffer::new(&actions.store(), window, cx),
            models,
            actions,
            bar: Bar::default(),
            shown: 0.0,
            quiet: 0,
            bounds: Rc::default(),
            dragging: false,
            handle: cx.focus_handle().tab_stop(true),
            input_focus: stops(cx),
            noise_focus: stops(cx),
            _tick: tick,
        }
    }

    fn on(&self, key: &str) -> bool {
        self.actions.store().bool(key)
    }

    fn set_on(&self, key: &'static str, on: bool) {
        self.actions.store().set(key, SettingValue::Bool(on)).ok();
    }

    fn set_noise(&self, suppression: bool, enhanced: bool) {
        let changes = [
            (registry::NOISE_SUPPRESSION, SettingValue::Bool(suppression)),
            (registry::ENHANCED_SUPPRESSION, SettingValue::Bool(enhanced)),
        ];
        self.actions.store().set_many(&changes).ok();
    }

    /// The push-to-talk mode is picked, and why its key does nothing if it
    /// does not: the sensitivity decides then.
    fn talk(&self, cx: &App) -> (bool, Option<Key>) {
        let store = self.actions.store();
        let mode = store.get(registry::INPUT_MODE);
        if mode != Some(SettingValue::Text(registry::PUSH_TO_TALK.into())) {
            return (false, None);
        }
        let key = (store.get(registry::PUSH_TO_TALK_KEY))
            .and_then(|v| v.as_int())
            .and_then(|code| i32::try_from(code).ok())
            .and_then(KeyCode::push_to_talk);
        let seen = (self.keys.as_ref()).is_some_and(|k| k.read(cx).status.push_to_talk_works());
        let problem = if key.is_none() {
            Some(Key::MicModeNoKey)
        } else {
            (!seen).then_some(Key::MicModeUnseen)
        };
        (true, problem)
    }

    /// The handle on a manual sensitivity, 0 to 100 from the left. The
    /// setting runs the other way: 100 sends everything.
    fn manual(&self) -> u8 {
        let sensitivity = self.actions.store().int(registry::SENSITIVITY);
        100 - u8::try_from(sensitivity.clamp(0, 100)).unwrap_or(50)
    }

    fn set_manual(&mut self, percent: u8, cx: &mut Context<Self>) {
        let value = SettingValue::Int(100 - i64::from(percent.min(100)));
        self.actions.store().set(registry::SENSITIVITY, value).ok();
        cx.notify();
    }

    fn noise(&self) -> Noise {
        Noise::of(
            self.on(registry::NOISE_SUPPRESSION),
            self.on(registry::ENHANCED_SUPPRESSION),
        )
    }

    /// Reads the level; draws again only when the bar changes.
    fn tick(&mut self, cx: &mut Context<Self>) {
        self.follow_test(cx);
        let level = self.meter.as_ref().and_then(|m| m.level());
        self.quiet = match level {
            Some(_) => 0,
            None => self.quiet.saturating_add(1),
        };
        let now = level.map_or(0.0, |l| percent_of(l.level_db));
        self.shown = now.max(self.shown - FALL);
        let bar = Bar {
            level: whole(self.shown),
            threshold: level.map_or(self.bar.threshold, |l| {
                l.threshold_db.map(|db| whole(percent_of(db)))
            }),
            open: level.is_some_and(|l| l.open),
            quiet: self.quiet >= QUIET_TICKS,
        };
        if bar != self.bar {
            self.bar = bar;
            cx.notify();
        }
    }

    fn drag_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let b = self.bounds.get();
        if b.size.width > px(0.) {
            self.set_manual(whole((x - b.left()) / b.size.width * 100.0), cx);
        }
    }

    fn handle_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let step = if ev.keystroke.modifiers.shift { 10 } else { 1 };
        let at = self.manual();
        let to = match ev.keystroke.key.as_str() {
            "left" | "down" => at.saturating_sub(step),
            "right" | "up" => at.saturating_add(step),
            "home" => 0,
            "end" => 100,
            _ => return,
        };
        self.set_manual(to, cx);
        cx.stop_propagation();
    }

    /// The bar: yellow up to the handle and green past it, all yellow while
    /// the microphone is closed. A key has no level to show a handle at.
    fn level_bar(&self, opens: Opens, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (auto, manual) = (opens == Opens::Automatic, opens == Opens::Manual);
        let threshold = match opens {
            Opens::Automatic => self.bar.threshold,
            Opens::Manual => Some(self.manual()).filter(|p| *p > 0),
            Opens::Key => None,
        };
        let at = threshold.unwrap_or(0);
        let share = |p: u8| relative(f32::from(p) / 100.0);
        let level = self.bar.level;
        let value = match threshold {
            Some(p) => Text::new(Key::MicDecibels).arg("db", format!("{:.0}", db_at(f32::from(p)))),
            None if auto => Text::new(Key::MicDecibelsUnknown),
            None => Text::new(Key::SettingOff),
        };
        let bounds = Rc::clone(&self.bounds);
        let (moving, ending) = (cx.entity().downgrade(), cx.entity().downgrade());
        let dragging = self.dragging;
        let fill = |from: u8, to: u8, color, name: &'static str| {
            div()
                .debug_selector(move || name.into())
                .absolute()
                .top_0()
                .bottom_0()
                .left(share(from))
                .w(share(to - from))
                .bg(color)
        };
        let track = div()
            .absolute()
            .top(px(8.))
            .h(px(8.))
            .w_full()
            .rounded_full()
            .overflow_hidden()
            .bg(c.bg_tertiary)
            .border_1()
            .border_color(c.border)
            .when(level > 0, |d| {
                d.child(fill(0, level.min(at), c.yellow, "mic-level-held"))
            })
            .when(level > at, |d| {
                let past = if self.bar.open { c.green } else { c.yellow };
                d.child(fill(at, level, past, "mic-level-sent"))
            });
        let bar = div()
            .id("mic-bar")
            .debug_selector(|| "mic-bar".into())
            .relative()
            .flex_1()
            .h(px(24.))
            .child(track)
            .child(
                canvas(
                    move |b, _, _| bounds.set(b),
                    move |_, (), window, _| {
                        if !dragging {
                            return;
                        }
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                let down = ev.pressed_button == Some(MouseButton::Left);
                                let x = ev.position.x;
                                drop(moving.update(cx, |m, cx| {
                                    m.dragging = down;
                                    if down {
                                        m.drag_to(x, cx);
                                    }
                                }));
                            }
                        });
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                drop(ending.update(cx, |m, cx| {
                                    m.dragging = false;
                                    cx.notify();
                                }));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .when(manual || threshold.is_some(), |d| {
                let focused = self.handle.is_focused(window);
                d.child(
                    div()
                        .debug_selector(|| "mic-handle".into())
                        .absolute()
                        .top(px(2.))
                        .left(share(at))
                        .ml(px(-5.))
                        .w(px(10.))
                        .h(px(20.))
                        .rounded(t.radius.sm)
                        .bg(if auto { c.interactive_muted } else { c.on_fill })
                        .border_2()
                        .border_color(if focused {
                            c.focus_ring
                        } else {
                            c.bg_secondary
                        }),
                )
            })
            .when(manual, |d| {
                d.cursor_pointer()
                    .track_focus(&self.handle)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                            window.focus(&this.handle, cx);
                            this.dragging = true;
                            this.drag_to(ev.position.x, cx);
                        }),
                    )
                    .on_key_down(cx.listener(|this, ev, _, cx| this.handle_key(ev, cx)))
            });
        let hint = self.bar.quiet.then(|| {
            let closed = mic_closed(self.models.read(cx).voice.read(cx));
            Text::new(closed.unwrap_or(Key::MicLevelNone)).resolve()
        });
        div()
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s4)
                    .child(bar)
                    .children((opens != Opens::Key).then(|| {
                        div()
                            .debug_selector(|| "mic-threshold".into())
                            .min_w(px(56.))
                            .text_right()
                            .text_size(t.text.sm)
                            .text_color(c.text_normal)
                            .child(value.resolve())
                    })),
            )
            .children(hint.map(|h| {
                div()
                    .debug_selector(|| "mic-hint".into())
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(h)
            }))
            .into_any_element()
    }
}

/// The microphone's parts of Voice & video. The window draws them between
/// its device rows.
pub(crate) struct MicParts {
    pub(crate) input_mode: AnyElement,
    /// What goes under the input volume; nothing while a key opens the
    /// microphone.
    pub(crate) sensitivity: Option<AnyElement>,
    pub(crate) test: AnyElement,
    pub(crate) processing: AnyElement,
}

/// Why the chosen mode does not work here.
fn mode_problem(why: Key, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .py(px(10.))
        .debug_selector(|| "mic-mode-problem".into())
        .text_size(t.text.xs)
        .text_color(t.colors.text_normal)
        .child(Text::new(why).resolve())
        .into_any_element()
}

impl MicrophoneSettings {
    fn mode_control(&self, talk: bool, set: SetSegment, cx: &App) -> AnyElement {
        let options = [("voice", Key::MicModeVoice), ("key", Key::VoiceKeyTalk)];
        let chosen = usize::from(talk);
        segments_control(
            "input_mode",
            &options,
            &self.input_focus,
            chosen,
            true,
            set,
            cx,
        )
        .pill()
        .into_any_element()
    }

    pub(crate) fn parts(&mut self, window: &Window, cx: &mut Context<Self>) -> MicParts {
        let me = cx.entity().downgrade();
        let pick = |set: fn(&Self, usize)| -> SetSegment {
            let me = me.clone();
            Rc::new(move |i, _, cx| {
                drop(me.update(cx, |m, cx| {
                    set(m, i);
                    cx.notify();
                }));
            })
        };
        let (talk, problem) = self.talk(cx);
        let input = self.mode_control(
            talk,
            pick(|m, i| {
                let mode = if i == 0 {
                    registry::VOICE_ACTIVITY
                } else {
                    registry::PUSH_TO_TALK
                };
                let store = m.actions.store();
                store
                    .set(registry::INPUT_MODE, SettingValue::Text(mode.into()))
                    .ok();
            }),
            cx,
        );
        let strong = self.noise() == Noise::Strong;
        let flag = |name: &str, key: &'static str, works: bool, cx: &mut Context<Self>| {
            let set: SetSwitch<Self> = Rc::new(move |m, on, cx| {
                m.set_on(key, on);
                cx.notify();
            });
            on_off(name, self.on(key), works, set, cx)
        };
        let auto = self.on(registry::AUTO_SENSITIVITY);
        let automatic = flag("sensitivity", registry::AUTO_SENSITIVITY, true, cx);
        let echo = flag("echo_cancellation", registry::ECHO_CANCELLATION, true, cx);
        let gain = flag("auto_gain", registry::AUTO_GAIN, true, cx);
        let soft = flag("soft_speech", registry::SOFT_SPEECH, strong, cx);
        let noise = segments(
            "noise",
            &[
                ("off", Key::SettingOff),
                ("normal", Key::MicNoiseNormal),
                ("strong", Key::MicNoiseStrong),
            ],
            &self.noise_focus,
            Noise::ALL
                .iter()
                .position(|n| *n == self.noise())
                .unwrap_or(0),
            true,
            pick(|m, i| {
                m.set_noise(i > 0, i == 2);
            }),
            window,
            cx,
        );
        // Only a key that works takes the sensitivity's place.
        let by_key = talk && problem.is_none();
        let bar = self.level_bar(
            match (by_key, auto) {
                (true, _) => Opens::Key,
                (false, true) => Opens::Automatic,
                (false, false) => Opens::Manual,
            },
            window,
            cx,
        );
        let test = self.test_row(cx);
        let buffer = self.buffer.row(strong, cx);
        let problem = problem.map(|why| mode_problem(why, cx));
        let input = div().py(px(8.)).flex().child(input).into_any_element();
        let (mode_rows, sensitivity) = if by_key {
            (vec![input, bar], None)
        } else {
            let rows = std::iter::once(input).chain(problem).collect();
            let automatic = AUTOMATIC.row(automatic, cx);
            let under = div().child(automatic).child(bar);
            let field = pages::field(SENSITIVITY.label, under, cx);
            (rows, Some(field))
        };
        MicParts {
            input_mode: section(Key::MicInputMode, mode_rows, cx),
            sensitivity,
            test,
            processing: section(
                Key::MicProcessingHeading,
                [
                    NOISE.row(noise, cx),
                    SOFT_SPEECH.row(soft, cx),
                    buffer,
                    ECHO.row(echo, cx),
                    GAIN.row(gain, cx),
                ],
                cx,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_is_linear_in_decibels_between_its_ends() {
        assert_eq!(whole(percent_of(-70.0)), 0);
        assert_eq!(whole(percent_of(-40.0)), 50);
        assert_eq!(whole(percent_of(0.0)), 100);
        assert!((db_at(50.0) + 40.0).abs() < 1e-4);
    }

    #[test]
    fn strong_needs_both_settings() {
        assert_eq!(Noise::of(false, true), Noise::Off);
        assert_eq!(Noise::of(true, false), Noise::Normal);
        assert_eq!(Noise::of(true, true), Noise::Strong);
    }
}
