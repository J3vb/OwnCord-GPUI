//! Links that name a thread or a forum post. The tree of channels does not
//! list them, so a thread nobody told this client about is read first.

use std::rc::Rc;

use gpui::{App, Entity, Task};
use owncord_client::ClientHandle;
use owncord_client::types::{ChannelId, JumpLanding, SessionId, WindowKey};
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::ViewModels;

use crate::desktop::links::set_jump;
use crate::desktop::notices::uncover;
use crate::window::main::main_window;

/// What [`ReadThread`] calls.
pub type Read = Rc<dyn Fn(SessionId, ChannelId, &mut App) -> Task<JumpLanding>>;

/// Reads one thread by its id. The thread itself arrives with the deltas,
/// which can be after the answer.
pub struct ReadThread(pub Read);

impl gpui::Global for ReadThread {}

/// Opens `thread` beside its parent. `None` while it is not a known thread;
/// `Some(false)` when its parent is not one this session shows.
pub(crate) fn open_known(
    session: SessionId,
    thread: ChannelId,
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> Option<bool> {
    let m = models.read(cx);
    let parent = m.threads.read(cx).get(session, thread)?.parent;
    if m.shown_tree().read(cx).channel(parent).is_none() {
        return Some(false);
    }
    let navigator = m.navigator.clone();
    let window_open = main_window(cx).is_some();
    navigator.update(cx, |n, cx| {
        let opened = n.open_channel(session, parent);
        let uncovered = uncover(n, window_open);
        if n.open_thread(thread) || opened || uncovered {
            cx.notify();
        }
    });
    Some(true)
}

/// Asks the server for `thread`; `answered` hears what came of it.
pub(crate) fn read(
    session: SessionId,
    thread: ChannelId,
    answered: impl FnOnce(JumpLanding, &mut App) + 'static,
    cx: &mut App,
) {
    let Some(read) = cx.try_global::<ReadThread>().map(|r| Rc::clone(&r.0)) else {
        return;
    };
    let answer = read(session, thread, cx);
    cx.spawn(async move |cx| {
        let landing = answer.await;
        cx.update(|cx| answered(landing, cx));
    })
    .detach();
}

/// The place a link names is not one the user can open.
pub(crate) fn unavailable(cx: &mut App) {
    Toast::new(ToastKind::Info, Text::new(Key::JumpChannelGone)).show(cx);
}

/// The place a link names could not be looked up.
pub(crate) fn not_read(cx: &mut App) {
    Toast::new(ToastKind::Error, Text::new(Key::JumpFailed)).show(cx);
}

/// How a click elsewhere gets to a message or a thread.
pub(crate) fn set_jumps(handle: &ClientHandle, cx: &mut App) {
    let jumper = handle.clone();
    let jump = move |session, channel, message, _: &mut App| {
        if let Err(e) = jumper.jump_to_message(session, WindowKey(channel), message) {
            tracing::debug!(error = %e, "jump not asked for");
        }
    };
    set_jump(Rc::new(jump), cx);
    let reader = handle.clone();
    cx.set_global(ReadThread(Rc::new(move |session, thread, cx| {
        crate::actions::chat::read_thread(&reader, session, thread, cx)
    })));
}
