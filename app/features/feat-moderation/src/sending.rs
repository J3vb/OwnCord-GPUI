//! A window that sends one request: it waits for the answer, closes when it
//! worked, and stays with what was typed when the server refused.

use gpui::{AnyWindowHandle, AsyncApp, Context, Entity, WeakEntity, Window};
use owncord_ui::dialog::close_later;
use owncord_ui::{OverlayHost, Text, Toast, ToastKind};

/// The request of a window.
pub(crate) struct Sending {
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    /// It is on its way.
    pub(crate) busy: bool,
    /// Why it was not sent, or refused.
    pub(crate) error: Option<Text>,
}

/// A window with a [`Sending`].
pub(crate) trait Sends: Sized + 'static {
    fn sending(&mut self) -> &mut Sending;

    /// Closes the window.
    fn close(&mut self, cx: &mut Context<Self>) {
        let sending = self.sending();
        close_later(&sending.host, cx.entity_id(), sending.window, cx);
    }

    /// Something else is in a field: the refusal is about what was there.
    fn typed(&mut self, cx: &mut Context<Self>) {
        if self.sending().error.take().is_some() {
            cx.notify();
        }
    }
}

impl Sending {
    /// For a window that opens on `host` in `window`.
    pub(crate) fn new(host: &Entity<OverlayHost>, window: &Window) -> Self {
        Self {
            host: host.downgrade(),
            window: window.window_handle(),
            busy: false,
            error: None,
        }
    }

    /// The request goes out.
    pub(crate) fn start(&mut self) {
        self.busy = true;
        self.error = None;
    }
}

/// How the request of `this` ended: a refusal is told in the window. The rest
/// is a toast, and so is a refusal when the window was closed meanwhile.
pub(crate) fn told<D: Sends>(this: &WeakEntity<D>, kind: ToastKind, said: Text, cx: &mut AsyncApp) {
    let refused = kind == ToastKind::Error;
    let open = this.update(cx, |this, cx| {
        this.sending().busy = false;
        if refused {
            this.sending().error = Some(said.clone());
        } else {
            this.close(cx);
        }
        cx.notify();
    });
    if !refused || open.is_err() {
        cx.update(|cx| Toast::new(kind, said).show(cx));
    }
}
