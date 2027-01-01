//! The bar with how loud the microphone is and where it opens.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, DispatchPhase, InteractiveElement as _, IntoElement as _, MouseButton,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Styled as _, Window, canvas, div,
    prelude::FluentBuilder as _, px, relative,
};
use owncord_ui::voice::mic_closed;
use owncord_ui::{Key, Text, Theme};

use super::{MicrophoneSettings, Opens, db_at};

impl MicrophoneSettings {
    /// The bar: yellow up to the handle and green past it, all yellow while
    /// the microphone is closed. A key has no level to show a handle at.
    pub(super) fn level_bar(
        &self,
        opens: Opens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
                    .child(owncord_ui::finger::finger_drags())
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
        let closed = (self.bar.quiet)
            .then(|| mic_closed(self.models.read(cx).voice.read(cx)))
            .flatten();
        let hint = closed.unwrap_or(if self.bar.heard {
            Key::MicLevelHeard
        } else {
            Key::MicLevelNone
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
            .child(
                div()
                    .debug_selector(|| "mic-hint".into())
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(Text::new(hint).resolve()),
            )
            .into_any_element()
    }
}
