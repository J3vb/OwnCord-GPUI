//! The focus while something is open over the call.

use gpui::{AnyWindowHandle, App, FocusHandle, Window};

/// What had the focus before a picker or a card took it.
pub(crate) struct Back {
    window: AnyWindowHandle,
    before: Option<FocusHandle>,
}

impl Back {
    /// Gives the focus to `to`.
    pub(crate) fn take(to: &FocusHandle, window: &mut Window, cx: &mut App) -> Self {
        let before = window.focused(cx);
        window.focus(to, cx);
        Self {
            window: window.window_handle(),
            before,
        }
    }

    /// Gives the focus to `to`, which takes the place of what is open.
    pub(crate) fn hand_on(self, to: &FocusHandle, window: &mut Window, cx: &mut App) -> Self {
        window.focus(to, cx);
        self
    }

    /// `from` closed: the focus goes back, unless it went elsewhere by now.
    pub(crate) fn give(self, from: &FocusHandle, cx: &mut App) {
        let Self { window, before } = self;
        let Some(before) = before else {
            return;
        };
        let from = from.clone();
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| {
                    if window.focused(cx).is_none() || from.contains_focused(window, cx) {
                        window.focus(&before, cx);
                    }
                })
                .ok();
        });
    }
}
