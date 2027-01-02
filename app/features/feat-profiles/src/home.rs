//! Profiles and the dialogs about a person belong to the main window. Asked
//! for in another one, such as the call's own, they open in the main window,
//! which comes to the front and shows that person's server.

use gpui::{App, Bounds, Pixels, WeakEntity, Window, point};
use owncord_client::types::SessionId;
use owncord_services::Person;

use crate::Profiles;
use crate::card::{GAP, WIDTH};

/// Runs `f` in the main window, for somebody of `session`.
pub(crate) fn at_home(
    profiles: &WeakEntity<Profiles>,
    session: SessionId,
    window: &mut Window,
    cx: &mut App,
    f: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let Some(this) = profiles.upgrade() else {
        return;
    };
    let this = this.read(cx);
    let here = window.window_handle();
    let Some(home) = this.window.filter(|home| *home != here) else {
        f(window, cx);
        return;
    };
    let actions = std::rc::Rc::clone(&this.actions);
    let navigator = this.models.read(cx).navigator.clone();
    actions.show_main_window(cx);
    navigator.update(cx, |n, cx| {
        if n.open_server(session) {
            cx.notify();
        }
    });
    // Once the profiles heard of that server. A main window that was closed
    // to the tray is a new one now: it only comes forward.
    cx.defer(move |cx| drop(home.update(cx, |_, window, cx| f(window, cx))));
}

/// Opens the profile of `person` beside `beside`, or in the middle of the
/// main window when that lies in another one.
pub(crate) fn open(
    profiles: &WeakEntity<Profiles>,
    person: Person,
    beside: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let (p, asked) = (profiles.clone(), window.window_handle());
    at_home(profiles, person.session, window, cx, move |window, cx| {
        let beside = if window.window_handle() == asked {
            beside
        } else {
            middle(window)
        };
        drop(p.update(cx, |p, cx| p.open(person, beside, window, cx)));
    });
}

fn middle(window: &Window) -> Bounds<Pixels> {
    let room = owncord_ui::room(window);
    let at = point(room.width / 2. - WIDTH / 2. - GAP, room.height / 5.);
    Bounds::new(at, gpui::Size::default())
}
