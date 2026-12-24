//! The keyboard stays in the settings window while it is open. A control
//! that goes away or cannot be used for a moment loses the focus; without
//! this the chat behind the window would type what comes next.

use gpui::{Context, FocusHandle, Window};

use crate::SettingsWindow;

/// The control that lost the focus and what has it in its place.
pub(crate) struct Lost {
    control: FocusHandle,
    now: FocusHandle,
}

impl SettingsWindow {
    /// What had the focus is gone: what lies around it takes it (an open
    /// dialog, or the window itself).
    pub(crate) fn keep_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab(cx).is_none() {
            return;
        }
        let now = window
            .focus_lost_restore_target(cx)
            .filter(|around| !around.contains(&self.focus, window))
            .unwrap_or_else(|| self.focus.clone());
        self.lost = window.focused(cx).map(|control| Lost {
            control,
            now: now.clone(),
        });
        window.focus(&now, cx);
    }

    /// Gives the focus back to a control that can be used again, unless
    /// something else took the focus meanwhile.
    pub(crate) fn give_focus_back(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lost.is_none() {
            return;
        }
        // Whether it can have the focus shows once this frame is drawn.
        cx.defer_in(window, |this, window, cx| {
            let waits = (this.lost.as_ref()).is_some_and(|l| l.now.is_focused(window));
            if !waits {
                this.lost = None;
            } else if let Some(lost) = this.lost.take_if(|l| l.control.is_rendered(window)) {
                window.focus(&lost.control, cx);
            }
        });
    }
}
