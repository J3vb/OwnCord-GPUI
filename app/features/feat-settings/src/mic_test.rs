//! The microphone test of Voice & video (UI-220): the user hears themselves
//! the way others will, on the chosen output. It ends with the page and with
//! the start of a call.
//!
//! The rules and texts follow J3vb/OwnCord
//! `Client/src/features/settings/voice-audio/voiceMicTest.ts` (AGPL-3.0).

use gpui::{AnyElement, Context, InteractiveElement as _, ParentElement as _, div};
use owncord_client::types::MicLevel;
use owncord_client::{MicTest, MicWatch};
use owncord_ui::{Button, ButtonKind, Key, Text};

use crate::microphone::MicrophoneSettings;
use crate::pages::Setting;

pub(crate) const TEST: Setting = Setting::noted("", Key::MicTest, Key::MicTestDesc);

/// Reads what the open microphone hears; dropping it stops watching.
pub trait MicMeter {
    /// The loudest level since the last reading; `None` while the
    /// microphone is not open.
    fn level(&self) -> Option<MicLevel>;
}

impl MicMeter for MicWatch {
    fn level(&self) -> Option<MicLevel> {
        MicWatch::level(self)
    }
}

/// A test that runs; dropping it ends it.
pub trait RunningMicTest {
    /// Nothing can be heard: no microphone or no output opens.
    fn failed(&self) -> bool;
}

impl RunningMicTest for MicTest {
    fn failed(&self) -> bool {
        MicTest::failed(self)
    }
}

/// The test and what its row says.
#[derive(Default)]
pub(crate) struct TestState {
    running: Option<Box<dyn RunningMicTest>>,
    /// Why it does not run, in the place of what it does.
    problem: Option<Key>,
}

impl MicrophoneSettings {
    fn in_call(&self, cx: &gpui::App) -> bool {
        self.models.read(cx).voice.read(cx).place().is_some()
    }

    fn end_test(&mut self, problem: Option<Key>, cx: &mut Context<Self>) {
        self.test.running = None;
        self.test.problem = problem;
        cx.notify();
    }

    /// Ends a test that a call or a missing device stops.
    pub(crate) fn follow_test(&mut self, cx: &mut Context<Self>) {
        let in_call = self.in_call(cx);
        if let Some(test) = &self.test.running {
            if in_call {
                self.end_test(Some(Key::MicTestInCall), cx);
            } else if test.failed() {
                self.end_test(Some(Key::MicTestFailed), cx);
            }
        }
    }

    fn press_test(&mut self, cx: &mut Context<Self>) {
        if self.test.running.is_some() {
            self.end_test(None, cx);
        } else if self.in_call(cx) {
            self.end_test(Some(Key::MicTestInCall), cx);
        } else {
            self.test.running = self.actions.test_microphone();
            self.test.problem = None;
            cx.notify();
        }
    }

    /// The row with the button.
    pub(crate) fn test_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let (kind, label) = if self.test.running.is_some() {
            (ButtonKind::Secondary, Key::MicTestStop)
        } else {
            (ButtonKind::Primary, Key::MicTestStart)
        };
        let me = cx.entity().downgrade();
        let button = Button::new("mic-test", kind, Text::new(label)).on_click(move |_, cx| {
            me.update(cx, |this, cx| this.press_test(cx)).ok();
        });
        let row = Setting {
            note: Some(self.test.problem.unwrap_or(Key::MicTestDesc)),
            ..TEST
        };
        row.row(div().debug_selector(|| "mic-test".into()).child(button), cx)
    }
}
