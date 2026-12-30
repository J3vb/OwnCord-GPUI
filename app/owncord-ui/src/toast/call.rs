//! The toasts of the call's own window.
//!
//! It has a stack of its own ([`Toasts::of_call`]) for what is said about the
//! call with [`Toast::show_in_call`]: a toast belongs to one window, which
//! knows whether the user is at it.

use gpui::{App, AppContext as _, Entity, Global, Pixels, WeakEntity};

use super::{Toast, ToastId, Toasts};

/// See [`toasts`].
struct CallToasts(WeakEntity<Toasts>);

impl Global for CallToasts {}

/// Those of the call's own window, while that is open.
pub(super) fn toasts(cx: &App) -> Option<Entity<Toasts>> {
    cx.try_global::<CallToasts>().and_then(|t| t.0.upgrade())
}

impl Toast {
    /// Shows the toast in the call's own window, or in the main one while the
    /// call has none.
    pub fn show_in_call(self, cx: &mut App) -> ToastId {
        match toasts(cx) {
            Some(toasts) => toasts.update(cx, |t, cx| t.push(self, cx)),
            None => self.show(cx),
        }
    }
}

impl Toasts {
    /// The toasts of the call's own window, for its root to draw over
    /// everything but the lowest `floor`. They are there until it lets go of
    /// them.
    pub fn of_call(floor: Pixels, cx: &mut App) -> Entity<Self> {
        let toasts = cx.new(|_| Self {
            floor,
            ..Self::default()
        });
        cx.set_global(CallToasts(toasts.downgrade()));
        toasts
    }
}
