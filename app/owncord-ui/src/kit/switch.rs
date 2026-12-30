//! The on/off switch, the current client's `.toggle`
//! (`Client/src/styles/app/settings.css` in J3vb/OwnCord).

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use crate::row_focus::{focus_ring_in, stops};
use crate::theme::Theme;

type OnChange = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// An on/off switch without a label of its own (the row beside it says
/// what it does). A click, Enter, Space or a left or right arrow turns it
/// over.
#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    on: bool,
    enabled: bool,
    selector: Option<SharedString>,
    stop: bool,
    on_change: Option<OnChange>,
}

impl Toggle {
    /// A switch.
    pub fn new(id: impl Into<ElementId>, on: bool) -> Self {
        Self {
            id: id.into(),
            on,
            enabled: true,
            selector: None,
            stop: stops(),
            on_change: None,
        }
    }

    /// Called with the new state.
    #[must_use]
    pub fn on_change(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }

    /// A switch that is not enabled shows its state and takes no input.
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The name tests find it by.
    #[must_use]
    pub fn selector(mut self, selector: impl Into<SharedString>) -> Self {
        self.selector = Some(selector.into());
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Kept while the switch is not enabled, so that the keyboard can come
        // back to it.
        let focus = window.use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle());
        let focus = focus.read(cx).clone().tab_stop(self.stop).tab_index(0);
        let c = Theme::of(cx).colors;
        let on = self.on;
        let selector = self.selector;
        let knob = div()
            .absolute()
            .top(px(3.))
            .left(px(if on { 19. } else { 3. }))
            .size(px(18.))
            .rounded_full()
            .bg(c.on_fill);
        let track = div()
            .id(self.id)
            .relative()
            .flex_none()
            .w(px(40.))
            .h(px(24.))
            .rounded_full()
            .bg(c.under_knob(if on { c.green } else { c.text_faint }))
            .when_some(selector, |d, s| d.debug_selector(move || s.to_string()))
            .child(knob);
        if !self.enabled {
            return track.opacity(0.5);
        }
        // Inside the track, in the knob's colour: it shows on both fills.
        let keyboard = focus.is_focused(window) && window.last_input_was_keyboard();
        let (click, keys) = (self.on_change.clone(), self.on_change);
        // Tab brings it into view.
        gpui_kit::base::revealed(track)
            .track_focus(&focus)
            .when(keyboard, |d| d.shadow(focus_ring_in(c.on_fill)))
            .cursor_pointer()
            .on_click(move |_, window, cx| {
                if let Some(change) = &click {
                    change(!on, window, cx);
                }
            })
            .on_key_down(move |ev, window, cx| {
                if !matches!(ev.keystroke.key.as_str(), "left" | "right") {
                    return;
                }
                if let Some(change) = &keys {
                    change(!on, window, cx);
                }
                cx.stop_propagation();
            })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::{AppContext as _, Context, Render, TestAppContext, size};

    use super::*;

    struct Page {
        said: Rc<RefCell<Vec<bool>>>,
        enabled: bool,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let said = Rc::clone(&self.said);
            let toggle = Toggle::new("switch", false)
                .enabled(self.enabled)
                .selector("switch")
                .on_change(move |on, _, _| said.borrow_mut().push(on));
            div().size_full().flex().child(toggle)
        }
    }

    fn page(cx: &mut TestAppContext, enabled: bool) -> (Vec<bool>, Vec<bool>) {
        crate::testing::init(cx);
        let said = Rc::new(RefCell::new(Vec::new()));
        let heard = Rc::clone(&said);
        let (_, _, mut vcx) = crate::testing::open_window(cx, size(px(100.), px(100.)), |_, cx| {
            cx.new(|_| Page {
                said: heard,
                enabled,
            })
        });
        vcx.run_until_parked();
        let at = vcx.debug_bounds("switch").unwrap();
        assert_eq!(at.size, size(px(40.), px(24.)));
        vcx.simulate_click(at.center(), gpui::Modifiers::none());
        let clicked = said.borrow().clone();
        said.borrow_mut().clear();
        vcx.update(|window, cx| window.focus_next(cx));
        vcx.run_until_parked();
        let keystroke = gpui::Keystroke::parse("space").unwrap();
        vcx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        vcx.simulate_event(gpui::KeyUpEvent { keystroke });
        vcx.run_until_parked();
        vcx.simulate_keystrokes("left right");
        let pressed = said.borrow().clone();
        (clicked, pressed)
    }

    #[gpui::test]
    fn a_click_and_the_keyboard_turn_a_switch_over(cx: &mut TestAppContext) {
        assert_eq!(page(cx, true), (vec![true], vec![true; 3]));
    }

    #[gpui::test]
    fn a_switch_that_is_not_enabled_takes_no_input(cx: &mut TestAppContext) {
        assert_eq!(page(cx, false), (vec![], vec![]));
    }
}
