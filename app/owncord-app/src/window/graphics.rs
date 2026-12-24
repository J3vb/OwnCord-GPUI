//! The graphics card the windows are drawn with (D-284): the user's pick is
//! handed to GPUI before its first window, and counts as working once a
//! frame is on the screen.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Task, Window};
use owncord_bridge::Quit;
use owncord_client::graphics::{CardProblem, CardStart, GraphicsCard, cards};
use owncord_client::{Persistence, SettingsStore};

/// What this start did about the card.
#[derive(Clone)]
pub struct Card(Rc<RefCell<CardStart>>, Arc<SettingsStore>);

impl gpui::Global for Card {}

/// Applies the pick; call it before GPUI starts.
pub fn pick(store: &Arc<SettingsStore>, persistence: &Persistence) -> Card {
    let marker = persistence.disk().map(|(p, _)| p.graphics_card_file());
    let start = CardStart::plan(store, marker, cards);
    #[cfg(windows)]
    if let Some(card) = start.card {
        gpui_renderer_d3d11::prefer_adapter(card.high, card.low);
    }
    Card(Rc::new(RefCell::new(start)), Arc::clone(store))
}

impl Card {
    /// The app starts without a window: the card is tried with the first.
    pub fn wait_for_window(&self) {
        self.0.borrow_mut().not_yet();
    }

    fn on_screen(&self) {
        let mut start = self.0.borrow_mut();
        if start.card.is_some() && passed_over() {
            tracing::warn!("the picked graphics card could not be used");
            start.fell_back(&self.1);
        } else {
            start.works();
        }
    }
}

/// Whether the windows are drawn with another card than the picked one.
fn passed_over() -> bool {
    #[cfg(windows)]
    let failed = gpui_renderer_d3d11::preferred_adapter_failed();
    #[cfg(not(windows))]
    let failed = false;
    failed
}

/// A window is about to open: the card is tried now.
pub fn try_card(cx: &App) {
    if let Some(card) = cx.try_global::<Card>() {
        card.0.borrow_mut().trying();
    }
}

/// Waits for the first frame of `window`, which has opened: the card works
/// then. So it does when the app quits in order before one (a window that
/// stayed minimised).
pub fn watch_first_frame(window: &mut Window, cx: &mut App) {
    // A callback runs as a frame starts: with the second, one is out.
    let Some(card) = (cx.try_global::<Card>().cloned()).filter(|c| c.0.borrow().is_tried()) else {
        return;
    };
    let quit = card.clone();
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |_, _| card.on_screen());
    });
    Quit::on_start(cx, move || quit.0.borrow_mut().works());
}

/// The cards to choose from, read off the UI thread, and why the picked one
/// is not in use.
pub fn choices(cx: &mut App) -> (Task<Vec<GraphicsCard>>, Option<CardProblem>) {
    let problem = cx.try_global::<Card>().and_then(|c| c.0.borrow().problem);
    (cx.background_executor().spawn(async { cards() }), problem)
}
