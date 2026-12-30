//! The reaction chips under a message (UI-27).

use gpui::{
    App, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::{Chip, LOCKED_OPACITY, OnPress, emoji_or_text};
use crate::clean::label_text;
use crate::kit::IconName;
use crate::row_focus::{pressable_if, stops};
use crate::text::{Key, Text};
use crate::theme::{Colors, Theme};

/// Called with the index of the chip clicked.
pub type OnChip = std::rc::Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Builds the hover tooltip of the chip at the index.
pub type ChipTooltip = std::rc::Rc<dyn Fn(usize, &mut Window, &mut App) -> gpui::AnyView>;

/// The reaction chips under a message (UI-27): emoji and count, the
/// viewer's own outlined in the accent with a tinted fill. A click toggles
/// the viewer's reaction.
#[derive(IntoElement)]
pub struct ReactionChips {
    id: ElementId,
    chips: Vec<Chip>,
    on_click: Option<OnChip>,
    on_add: Option<OnPress>,
    /// Why the + chip does nothing now.
    add_off: Option<SharedString>,
    dimmed: bool,
    tooltip: Option<ChipTooltip>,
    /// Whether Tab stops at the chips.
    stops: bool,
    log: bool,
}

impl ReactionChips {
    /// The chips of one message; `id` must be unique in the list.
    pub fn new(id: impl Into<ElementId>, chips: Vec<Chip>) -> Self {
        Self {
            id: id.into(),
            chips,
            on_click: None,
            on_add: None,
            add_off: None,
            dimmed: false,
            tooltip: None,
            stops: stops(),
            log: false,
        }
    }

    /// The squarer chips of the Log looks.
    #[must_use]
    pub fn log(mut self, on: bool) -> Self {
        self.log = on;
        self
    }

    /// Hovering a chip shows the view `f` builds (who reacted).
    #[must_use]
    pub fn tooltip(mut self, f: ChipTooltip) -> Self {
        self.tooltip = Some(f);
        self
    }

    /// Clicks toggle the viewer's reaction; without it the chips only show.
    #[must_use]
    pub fn on_click(mut self, f: OnChip) -> Self {
        self.on_click = Some(f);
        self
    }

    /// Greys the chips out: the viewer may not react now.
    #[must_use]
    pub fn dimmed(mut self) -> Self {
        self.dimmed = true;
        self
    }

    /// Adds the + chip greyed out, with `why` as its tooltip.
    #[must_use]
    pub fn add_off(mut self, why: SharedString) -> Self {
        self.add_off = Some(why);
        self
    }

    /// Adds the + chip after the others ("Add reaction"), which calls `f`.
    #[must_use]
    pub fn on_add(mut self, f: OnPress) -> Self {
        self.on_add = Some(f);
        self
    }
}

impl RenderOnce for ReactionChips {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        // The chips of the current client (J3vb/OwnCord's `messages.css`, and
        // `deck-chat.css` for Log).
        let shade = |alpha| Hsla {
            a: alpha,
            ..c.accent
        };
        let (fill, hovered, edge) = (shade(0.15), shade(0.3), shade(0.3));
        let (dimmed, stops, log) = (self.dimmed, self.stops, self.log);
        let radius = if log { t.radius.sm } else { t.radius.md };
        let add_id = ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "add".into());
        let add_chip = move || plus_chip(add_id, radius, c);
        let add = match (self.add_off, self.on_add) {
            (Some(why), _) => Some(
                add_chip()
                    .opacity(LOCKED_OPACITY)
                    .tooltip(crate::kit::tooltip(why)),
            ),
            (None, Some(f)) => Some(
                pressable_if(self.stops, add_chip(), cx)
                    .cursor_pointer()
                    .hover(move |s| s.border_color(c.text_muted))
                    .tooltip(crate::kit::tooltip(
                        Text::new(Key::MenuAddReaction).resolve(),
                    ))
                    .on_click(move |_, window, cx| f(window, cx)),
            ),
            (None, None) => None,
        };
        div()
            .flex()
            .flex_wrap()
            .gap(t.space.s1)
            .mt(t.space.s1)
            .children(self.chips.into_iter().enumerate().map(|(ix, chip)| {
                let chip_el = div()
                    .debug_selector(move || format!("reaction-chip-{ix}"))
                    .id(ElementId::NamedChild(
                        std::sync::Arc::new(self.id.clone()),
                        ix.to_string().into(),
                    ))
                    .h(px(24.))
                    .px(t.space.s2)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(t.space.s1)
                    .when(log, |d| d.min_w(px(24.)))
                    .rounded(radius)
                    .border_1()
                    .text_size(t.text.md)
                    .when(dimmed, |d| d.opacity(LOCKED_OPACITY))
                    .bg(fill)
                    .border_color(match (chip.mine, log) {
                        (true, _) => c.accent,
                        (false, true) => c.border_control,
                        (false, false) => edge,
                    })
                    .child(emoji_or_text(
                        chip.picture,
                        label_text(&chip.emoji),
                        px(18.),
                    ))
                    .child(
                        div()
                            .text_size(t.text.xs)
                            .text_color(c.text_normal)
                            .child(chip.count.to_string()),
                    );
                let chip_el = match &self.tooltip {
                    Some(f) => {
                        let f = std::rc::Rc::clone(f);
                        chip_el.tooltip(move |window, cx| f(ix, window, cx))
                    }
                    None => chip_el,
                };
                match &self.on_click {
                    Some(f) => {
                        let f = std::rc::Rc::clone(f);
                        pressable_if(stops, chip_el, cx)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hovered))
                            .on_click(move |_, window, cx| f(ix, window, cx))
                    }
                    None => chip_el,
                }
            }))
            .children(add)
    }
}

/// The dashed + chip.
fn plus_chip(id: ElementId, radius: Pixels, c: Colors) -> Stateful<Div> {
    div()
        .debug_selector(|| "reaction-add".into())
        .id(id)
        .h(px(24.))
        .px(px(6.))
        .flex()
        .items_center()
        .rounded(radius)
        .border_1()
        .border_dashed()
        .border_color(c.border_control)
        .text_color(c.text_muted)
        .child(crate::kit::icon(IconName::FaceSlightlySmilingPlus).size(px(16.)))
}
