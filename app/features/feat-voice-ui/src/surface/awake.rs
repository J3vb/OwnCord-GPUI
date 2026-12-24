//! The display stays on while pictures of the call show: nobody touches mouse
//! or keyboard while they watch, and no system notices the pictures by itself.
//!
//! One look at all surfaces every few seconds decides it for the app. So a
//! still screen that sends nothing counts too, and nothing holds the display
//! by mistake after its window or the call is gone.

use std::rc::Rc;
use std::time::Duration;

use gpui::{App, BorrowAppContext as _, Entity, Global, Task, WeakEntity};

use super::Surface;
use crate::CallActions;

/// How often it is looked whether pictures show: shorter than any system
/// waits before it turns the display off.
const LOOK: Duration = Duration::from_secs(5);

struct Awake {
    actions: Rc<dyn CallActions>,
    surfaces: Vec<WeakEntity<Surface>>,
    /// The display is kept on.
    hold: Option<Task<()>>,
    /// Runs while there are surfaces.
    looks: Option<Task<()>>,
}

impl Global for Awake {}

/// Lets the surfaces that [`watch`] is told of keep the display on.
pub(crate) fn init(actions: Rc<dyn CallActions>, cx: &mut App) {
    cx.set_global(Awake {
        actions,
        surfaces: Vec::new(),
        hold: None,
        looks: None,
    });
}

/// `surface` keeps the display on while it shows pictures.
pub(super) fn watch(surface: &Entity<Surface>, cx: &mut App) {
    if !cx.has_global::<Awake>() {
        return;
    }
    let surface = surface.downgrade();
    cx.update_global(|awake: &mut Awake, cx| {
        awake.surfaces.push(surface);
        awake.looks.get_or_insert_with(|| {
            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(LOOK).await;
                    if !cx.update(look) {
                        return;
                    }
                }
            })
        });
    });
}

/// Whether there is anything left to look at.
fn look(cx: &mut App) -> bool {
    cx.update_global(|awake: &mut Awake, cx| {
        let mut shows = false;
        awake.surfaces.retain(|s| {
            let live = s.upgrade();
            shows |= live.as_ref().is_some_and(|s| s.read(cx).on_screen());
            live.is_some()
        });
        if !shows {
            awake.hold = None;
        } else if awake.hold.is_none() {
            awake.hold = Some(awake.actions.keep_display_on(cx));
        }
        let left = !awake.surfaces.is_empty();
        if !left {
            awake.looks = None;
        }
        left
    })
}
