//! The zoom level (D-224): the whole window is drawn larger or smaller, as
//! the current client's webview zoom does. Levels and keys as J3vb/OwnCord
//! `Client/src/features/zoom`.

use std::sync::Arc;

use gpui::{App, KeyBinding, Window, actions};
use owncord_client::settings::registry::{self, DEFAULT_ZOOM, ZOOM_LEVELS};
use owncord_client::{SettingValue, SettingsStore};

actions!(
    zoom,
    [
        /// Draws everything one level larger (Ctrl + +).
        ZoomIn,
        /// Draws everything one level smaller (Ctrl + -).
        ZoomOut,
        /// Draws everything at its own size again (Ctrl + 0).
        ResetZoom
    ]
);

/// The keys work everywhere in the window, a text field included.
pub fn bind_keys(cx: &mut App) {
    // The first key of an action is the one the Keybinds page shows. `add`
    // and `subtract` are the number pad on Linux; `à` is the 0 key of
    // layouts where digits need Shift.
    cx.bind_keys(["ctrl-+", "ctrl-=", "ctrl-add"].map(|k| KeyBinding::new(k, ZoomIn, None)));
    cx.bind_keys(["ctrl--", "ctrl-_", "ctrl-subtract"].map(|k| KeyBinding::new(k, ZoomOut, None)));
    cx.bind_keys(["ctrl-0", "ctrl-à"].map(|k| KeyBinding::new(k, ResetZoom, None)));
}

/// Binds the keys and moves the stored level on them.
pub fn init(store: &Arc<SettingsStore>, cx: &mut App) {
    bind_keys(cx);
    let s = Arc::clone(store);
    cx.on_action(move |_: &ZoomIn, _| save(&s, step(level(&s), 1)));
    let s = Arc::clone(store);
    cx.on_action(move |_: &ZoomOut, _| save(&s, step(level(&s), -1)));
    let s = Arc::clone(store);
    cx.on_action(move |_: &ResetZoom, _| save(&s, DEFAULT_ZOOM));
}

fn level(store: &SettingsStore) -> i64 {
    store
        .get(registry::ZOOM)
        .and_then(|v| v.as_int())
        .unwrap_or(DEFAULT_ZOOM)
}

fn save(store: &SettingsStore, level: i64) {
    store.set(registry::ZOOM, SettingValue::Int(level)).ok();
}

/// The level `by` places from `level`, at most the last one that way.
fn step(level: i64, by: isize) -> i64 {
    ZOOM_LEVELS
        .iter()
        .position(|l| *l == level)
        .and_then(|at| ZOOM_LEVELS.get(at.checked_add_signed(by)?))
        .copied()
        .unwrap_or(level)
}

/// Draws `window` at the stored level.
pub fn apply(store: &SettingsStore, window: &mut Window, cx: &mut App) {
    #[expect(clippy::cast_precision_loss, reason = "a level is 50 to 200")]
    let zoom = level(store) as f32 / 100.;
    window.set_content_zoom(zoom, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, Styled as _,
        div, px, size,
    };
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn a_step_stops_at_the_ends() {
        assert_eq!((step(100, 1), step(100, -1)), (110, 90));
        assert_eq!((step(200, 1), step(50, -1)), (200, 50));
    }

    struct Corner(Rc<Cell<u32>>);

    impl Render for Corner {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let hits = Rc::clone(&self.0);
            div().size_full().flex().justify_end().child(
                div()
                    .debug_selector(|| "corner".into())
                    .size(px(40.))
                    .on_mouse_down(MouseButton::Left, move |_, _, _| hits.set(hits.get() + 1)),
            )
        }
    }

    /// The keys walk the levels and save them, the window's content gets
    /// less room as it grows, and a click lands on what is drawn under the
    /// mouse at every level.
    #[gpui::test]
    fn the_keys_zoom_the_window_and_clicks_still_land(cx: &mut gpui::TestAppContext) {
        owncord_ui::testing::init(cx);
        let store = Arc::new(SettingsStore::new());
        cx.update(|cx| {
            crate::follow::appearance::follow(Arc::clone(&store), cx).detach();
        });
        let hits = Rc::new(Cell::new(0));
        let window = cx.add_window(|_, _| Corner(Rc::clone(&hits)));
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        vcx.simulate_resize(size(px(800.), px(600.)));
        vcx.run_until_parked();
        let zoom = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|w, _| (w.content_zoom(), w.viewport_size().width))
        };
        assert_eq!(zoom(&mut vcx), (1., px(800.)));
        for (key, level) in [("ctrl-+", 110), ("ctrl-=", 125), ("ctrl-add", 150)] {
            vcx.simulate_keystrokes(key);
            assert_eq!(super::level(&store), level, "{key}");
        }
        vcx.run_until_parked();
        let (drawn, room) = zoom(&mut vcx);
        assert_eq!(drawn, 1.5);
        assert!((f32::from(room) - 800. / 1.5).abs() < 0.01, "{room:?}");

        // The corner is 60 window pixels wide now.
        vcx.simulate_click(gpui::point(px(745.), px(55.)), gpui::Modifiers::none());
        assert_eq!(hits.get(), 1);
        vcx.simulate_click(gpui::point(px(735.), px(20.)), gpui::Modifiers::none());
        assert_eq!(hits.get(), 1, "left of it");

        vcx.simulate_keystrokes("ctrl--");
        assert_eq!(super::level(&store), 125);
        vcx.simulate_keystrokes("ctrl-0");
        vcx.run_until_parked();
        assert_eq!(zoom(&mut vcx), (1., px(800.)));
    }
}
