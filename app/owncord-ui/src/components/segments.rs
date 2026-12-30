//! A row of blocks with one of them chosen, the current client's
//! `.segmented` (`Client/src/styles/app/deck-settings.css` in J3vb/OwnCord).

use std::rc::Rc;

use gpui::{
    App, Div, ElementId, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::kit::mention_pill;
use crate::row_focus::focus_ring;
use crate::theme::{Theme, ThemeTokens};

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

struct Segment {
    suffix: SharedString,
    label: SharedString,
    count: u32,
}

/// How the blocks are drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Blocks,
    Pill,
    Raised,
}

/// A segmented control `<name>` with a block `<name>-<suffix>` per
/// [`segment`](Self::segment), the chosen one filled and underlined. A block
/// is picked by click, Enter or Space; the left and right arrows step to the
/// one beside it and take the keyboard along.
#[derive(IntoElement)]
pub struct Segments {
    name: SharedString,
    chosen: usize,
    segments: Vec<Segment>,
    enabled: bool,
    fill: bool,
    look: Look,
    focus: Vec<FocusHandle>,
    on_pick: Option<OnPick>,
}

impl Segments {
    /// A control with the block at `chosen` filled.
    pub fn new(name: impl Into<SharedString>, chosen: usize) -> Self {
        Self {
            name: name.into(),
            chosen,
            segments: Vec::new(),
            enabled: true,
            fill: false,
            look: Look::Blocks,
            focus: Vec::new(),
            on_pick: None,
        }
    }

    /// Adds a block.
    #[must_use]
    pub fn segment(
        mut self,
        suffix: impl Into<SharedString>,
        label: impl Into<SharedString>,
    ) -> Self {
        self.segments.push(Segment {
            suffix: suffix.into(),
            label: label.into(),
            count: 0,
        });
        self
    }

    /// A red count beside the label of the block added last; none for 0.
    #[must_use]
    pub fn count(mut self, count: u32) -> Self {
        if let Some(last) = self.segments.last_mut() {
            last.count = count;
        }
        self
    }

    /// Takes the width of its parent, the blocks equally wide, on more
    /// lines when it has to.
    #[must_use]
    pub fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }

    /// Rounded ends, the chosen block filled with the accent: the current
    /// client's input mode (`.level-options`, `Client/src/styles/app/settings.css`).
    #[must_use]
    pub fn pill(mut self) -> Self {
        self.look = Look::Pill;
        self
    }

    /// The tabs of a panel: equal blocks in a sunken strip with the chosen
    /// one raised, as the Direct panel's `.deck-direct-tabs`.
    #[must_use]
    pub fn raised(mut self) -> Self {
        self.fill = true;
        self.look = Look::Raised;
        self
    }

    /// A control that is not enabled shows its value and takes no input.
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The focus of each block, for an owner that puts the keyboard there
    /// itself. Without it the control keeps its own.
    #[must_use]
    pub fn focus(mut self, focus: &[FocusHandle]) -> Self {
        self.focus = focus.to_vec();
        self
    }

    /// Called with the place of the block picked.
    #[must_use]
    pub fn on_pick(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(f));
        self
    }
}

/// Equally wide in a control that fills, or no narrower than a short word.
fn widen(block: Stateful<Div>, fill: bool) -> Stateful<Div> {
    if fill {
        block.flex_1()
    } else {
        block.min_w(px(52.))
    }
}

/// The look of the block at `i`, chosen or not.
fn dress(
    block: Stateful<Div>,
    (i, on): (usize, bool),
    (fill, look): (bool, Look),
    t: &ThemeTokens,
) -> Stateful<Div> {
    let c = t.colors;
    // What a block that is not chosen looks like, over the lines between.
    let idle = |block: Stateful<Div>| {
        block
            .when(fill, |d| d.bg(c.bg_secondary))
            .text_color(c.text_muted)
    };
    match look {
        Look::Raised => {
            let block = widen(block.h(px(28.)).px(px(8.)).rounded(px(6.)), fill)
                .text_size(t.text.md)
                .font_weight(FontWeight::SEMIBOLD);
            if on {
                block.bg(c.bg_primary).text_color(c.header_primary)
            } else {
                block.text_color(c.text_muted)
            }
        }
        Look::Pill => {
            let block = block.h(px(30.)).px(t.space.s3).rounded(t.radius.pill);
            let block = widen(block, fill).text_size(t.text.sm);
            if on {
                block.bg(c.accent).text_color(c.on_accent)
            } else {
                idle(block)
            }
        }
        Look::Blocks => {
            let block = widen(block.h(px(28.)).px(px(10.)), fill)
                .text_size(t.text.sm)
                .when(!fill && i > 0, |d| {
                    d.border_l_1().border_color(c.border_control)
                });
            if !on {
                return idle(block);
            }
            let under = div().absolute().left_0().right_0().bottom_0().h(px(2.));
            block
                .bg(c.bg_active)
                .text_color(c.header_primary)
                .font_weight(FontWeight::SEMIBOLD)
                .child(under.bg(c.text_normal))
        }
    }
}

impl RenderOnce for Segments {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (name, chosen, fill, enabled) = (self.name, self.chosen, self.fill, self.enabled);
        let look = self.look;
        let count = self.segments.len();
        let mut focus = self.focus;
        for segment in self.segments.iter().skip(focus.len()) {
            let key = ElementId::from(SharedString::from(format!("{name}-{}", segment.suffix)));
            let own = window.use_keyed_state(key, cx, |_, cx| cx.focus_handle());
            focus.push(own.read(cx).clone());
        }
        let stops: Rc<[FocusHandle]> = focus.into();
        let ring = focus_ring(cx);
        let blocks: Vec<_> = (self.segments.into_iter().enumerate())
            .map(|(i, segment)| {
                let on = i == chosen;
                let id = SharedString::from(format!("{name}-{}", segment.suffix));
                let selector = id.to_string();
                let block = div()
                    .id(id)
                    .debug_selector(move || selector.clone())
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.));
                let block = dress(block, (i, on), (fill, look), &t)
                    .child(segment.label)
                    .when(segment.count > 0, |d| {
                        d.child(mention_pill(segment.count, cx))
                    });
                if !enabled {
                    return block.opacity(0.5);
                }
                let Some(focus) = stops.get(i) else {
                    return block;
                };
                let (click, keys) = (self.on_pick.clone(), self.on_pick.clone());
                let stops = Rc::clone(&stops);
                block
                    .track_focus(&focus.clone().tab_stop(true).tab_index(0))
                    .cursor_pointer()
                    .when(!on, |d| d.hover(move |s| s.bg(c.bg_hover)))
                    .when(
                        focus.is_focused(window) && window.last_input_was_keyboard(),
                        |d| d.shadow(ring.clone()),
                    )
                    .on_click(move |_, window, cx| {
                        if let Some(pick) = &click {
                            pick(i, window, cx);
                        }
                    })
                    .on_key_down(move |ev, window, cx| {
                        let to = match ev.keystroke.key.as_str() {
                            "left" => (chosen + count - 1) % count,
                            "right" => (chosen + 1) % count,
                            _ => return,
                        };
                        if let Some(pick) = &keys {
                            pick(to, window, cx);
                        }
                        if let Some(stop) = stops.get(to) {
                            window.focus(stop, cx);
                        }
                        cx.stop_propagation();
                    })
            })
            .collect();
        frame(fill, look, &t).children(blocks)
    }
}

/// The box around the blocks.
fn frame(fill: bool, look: Look, t: &ThemeTokens) -> Div {
    let c = t.colors;
    let frame = div().flex().overflow_hidden().border_1();
    if look == Look::Raised {
        return (frame.w_full().gap(px(2.)).p(px(2.)))
            .rounded(t.radius.md)
            .bg(c.bg_tertiary)
            .border_color(c.border);
    }
    let pill = look == Look::Pill;
    frame
        .rounded(if pill { t.radius.pill } else { t.radius.sm })
        .border_color(c.border_control)
        .when(fill, |d| d.w_full().flex_wrap().gap(px(1.)).bg(c.border))
        .when(pill, |d| d.p(px(2.)).bg(c.bg_secondary))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::{AppContext as _, Context, Render, TestAppContext, VisualTestContext, size};

    use super::*;

    struct Page {
        picked: Rc<RefCell<Vec<usize>>>,
        enabled: bool,
        fill: bool,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let picked = Rc::clone(&self.picked);
            let control = Segments::new("tabs", 0)
                .segment("one", "Chats")
                .segment("two", "A much longer label")
                .count(3)
                .enabled(self.enabled)
                .fill(self.fill)
                .on_pick(move |i, _, _| picked.borrow_mut().push(i));
            div().w(px(400.)).flex().child(control)
        }
    }

    fn page(
        cx: &mut TestAppContext,
        enabled: bool,
        fill: bool,
    ) -> (Rc<RefCell<Vec<usize>>>, VisualTestContext) {
        crate::testing::init(cx);
        let picked = Rc::new(RefCell::new(Vec::new()));
        let said = Rc::clone(&picked);
        let (_, _, vcx) = crate::testing::open_window(cx, size(px(500.), px(200.)), |_, cx| {
            cx.new(|_| Page {
                picked: said,
                enabled,
                fill,
            })
        });
        vcx.run_until_parked();
        (picked, vcx)
    }

    fn press(vcx: &mut VisualTestContext, key: &'static str) {
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        vcx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        vcx.simulate_event(gpui::KeyUpEvent { keystroke });
        vcx.run_until_parked();
    }

    #[gpui::test]
    fn a_block_is_picked_by_click_and_by_keyboard(cx: &mut TestAppContext) {
        let (picked, mut vcx) = page(cx, true, false);
        let second = vcx.debug_bounds("tabs-two").unwrap();
        vcx.simulate_click(second.center(), gpui::Modifiers::none());
        vcx.update(|window, cx| window.focus_next(cx));
        vcx.run_until_parked();
        press(&mut vcx, "right");
        press(&mut vcx, "space");
        assert_eq!(*picked.borrow(), [1, 1, 1]);
    }

    #[gpui::test]
    fn a_control_that_is_not_enabled_takes_no_input(cx: &mut TestAppContext) {
        let (picked, mut vcx) = page(cx, false, false);
        let second = vcx.debug_bounds("tabs-two").unwrap();
        vcx.simulate_click(second.center(), gpui::Modifiers::none());
        assert!(picked.borrow().is_empty());
    }

    #[gpui::test]
    fn filled_blocks_are_equally_wide(cx: &mut TestAppContext) {
        let (_, mut vcx) = page(cx, true, true);
        let [one, two] = ["tabs-one", "tabs-two"].map(|n| vcx.debug_bounds(n).unwrap());
        assert!((one.size.width - two.size.width).abs() <= px(1.));
        assert!(one.size.width > px(190.));
    }
}
