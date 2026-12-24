//! What the main window is drawn with, for the log and a report: the
//! graphics card and its driver, and the screen's scale.

use std::sync::{Mutex, MutexGuard, PoisonError};

use gpui::{Context, Window};
use owncord_client::diagnostics::{Card, Drawing};

/// The main window's, once it opened.
static NOW: Mutex<Option<Drawing>> = Mutex::new(None);

fn now() -> MutexGuard<'static, Option<Drawing>> {
    NOW.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What is known now.
pub fn drawing() -> Option<Drawing> {
    now().clone()
}

/// Notes it for `window`, which opens, and again when the window comes to a
/// screen of another scale.
pub fn follow_window<T: 'static>(window: &mut Window, cx: &mut Context<T>) {
    note(window);
    cx.observe_window_bounds(window, |_, window, _| {
        // Not for every step of a window that is made larger.
        if now().as_ref().is_some_and(|d| d.scale != scale(window)) {
            note(window);
        }
    })
    .detach();
}

/// The screen's own: the zoom level is a setting.
fn scale(window: &Window) -> f32 {
    (window.scale_factor() / window.content_zoom() * 100.).round() / 100.
}

fn note(window: &Window) {
    let card = window.gpu_specs().map(|specs| Card {
        name: specs.device_name,
        driver: format!("{} {}", specs.driver_name, specs.driver_info)
            .trim()
            .to_owned(),
        by_processor: specs.is_software_emulated,
    });
    let drawing = Drawing {
        scale: scale(window),
        card,
    };
    let card = drawing.card.as_ref();
    tracing::info!(
        card = card.map(|c| c.name.as_str()),
        driver = card.map(|c| c.driver.as_str()),
        by_processor = card.map(|c| c.by_processor),
        scale = drawing.scale,
        "what the window is drawn with"
    );
    *now() = Some(drawing);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Empty, TestAppContext};

    /// One test: what is known is the process's.
    #[gpui::test]
    fn the_scale_is_the_screens_whatever_the_zoom(cx: &mut TestAppContext) {
        struct Main;
        impl gpui::Render for Main {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
                Empty
            }
        }

        let (_, cx) = cx.add_window_view(|window, cx| {
            follow_window(window, cx);
            Main
        });
        let first = drawing().unwrap();
        // GPUI's test windows have no card.
        assert_eq!((first.scale, first.card.clone()), (2., None));
        cx.update(|window, cx| window.set_content_zoom(1.5, cx));
        cx.run_until_parked();
        assert_eq!(drawing(), Some(first));
    }
}
