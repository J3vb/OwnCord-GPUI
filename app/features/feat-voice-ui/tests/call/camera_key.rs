//! The camera's keys, and its preview, under the settings and dialogs.

use std::cell::Cell;

use gpui::{FocusHandle, InteractiveElement as _};
use owncord_ui::chrome::SETTINGS_CONTEXT;
use owncord_ui::overlay::OVERLAY_CONTEXT;
use owncord_viewmodel::SettingsTab;

use super::*;

/// A text field in a dialog or in the settings.
struct Field(&'static str, FocusHandle);

impl Render for Field {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let field = div().key_context("Input").track_focus(&self.1);
        div().key_context(self.0).child(field)
    }
}

impl Call {
    fn settings(&mut self, open: bool) {
        self.vcx.update(|_, cx| {
            let navigator = self.models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                if open {
                    n.open_settings(SettingsTab::Appearance);
                } else {
                    n.close_settings();
                }
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
    }

    fn wants_the_camera(&mut self) -> bool {
        self.frames(2);
        self.pictures.stage().preview_wanted()
    }
}

/// In a text field there the keys paste plain text; the camera would go on
/// where nobody sees it.
#[gpui::test]
fn the_camera_keys_paste_in_the_settings_and_in_a_dialog(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.pictures.add_preview(HD, 10);
    let pasted = Rc::new(Cell::new(0));
    let count = Rc::clone(&pasted);
    c.vcx.update(|w, cx| {
        w.activate_window();
        cx.on_action(move |_: &owncord_ui::kit::Paste, _| count.set(count.get() + 1));
    });
    for (n, context) in [SETTINGS_CONTEXT, OVERLAY_CONTEXT].into_iter().enumerate() {
        c.vcx.update(|w, cx| {
            let focus = cx.focus_handle();
            w.focus(&focus, cx);
            let field = AnyView::from(cx.new(|_| Field(context, focus)));
            c.host.update(cx, |h, cx| {
                h.volumes = Some(field);
                cx.notify();
            });
        });
        c.vcx.run_until_parked();
        c.vcx.simulate_keystrokes("ctrl-shift-v");
        assert!(!c.wants_the_camera(), "{context}");
        assert_eq!(pasted.get(), n + 1);
    }
}

/// Also while nothing in the settings has the keyboard; and a preview that
/// was open goes with its camera.
#[gpui::test]
fn no_preview_is_open_under_the_settings(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.pictures.add_preview(HD, 10);
    let press = Rc::clone(&c.ui.camera);
    c.vcx.update(|w, cx| press(w, cx));
    assert!(c.wants_the_camera(), "above the voice panel");
    c.settings(true);
    assert!(!c.wants_the_camera());
    c.vcx.simulate_keystrokes("ctrl-shift-v");
    assert!(!c.wants_the_camera());
    c.settings(false);
    assert!(!c.shown("camera-preview"), "it does not come back");
    c.vcx.simulate_keystrokes("ctrl-shift-v");
    assert!(c.wants_the_camera());
}
