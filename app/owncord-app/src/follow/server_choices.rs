//! What the user chose for a server on this PC, such as muted channels, folded
//! groups and how loud somebody is in calls: it goes when they remove the
//! server, so the next person who adds it starts anew.

use gpui::{App, Entity, Global, WeakEntity};
use owncord_client::ClientHandle;
use owncord_viewmodel::{Layout, NotifyLevels, ViewModels};

struct Choices {
    levels: WeakEntity<NotifyLevels>,
    layout: WeakEntity<Layout>,
}

impl Global for Choices {}

/// The choices are those of `models`.
pub(crate) fn follow(models: &Entity<ViewModels>, cx: &mut App) {
    let m = models.read(cx);
    let choices = Choices {
        levels: m.notify_levels.downgrade(),
        layout: m.layout.downgrade(),
    };
    cx.set_global(choices);
}

/// Drops the choices for the server with `key`: it left the saved list.
pub(crate) fn removed(key: &str, client: &ClientHandle, cx: &mut App) {
    client.forget_peer_volumes(key);
    let Some(Choices { levels, layout }) = cx.try_global::<Choices>() else {
        return;
    };
    let (levels, layout) = (levels.clone(), layout.clone());
    let _ = levels.update(cx, |l, cx| l.forget_server(key, cx));
    let _ = layout.update(cx, |l, cx| {
        if l.forget_server(key) {
            cx.notify();
        }
    });
}
