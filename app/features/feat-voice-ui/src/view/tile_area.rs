//! The space for the tiles: its size, and each tile at its place.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Size, Styled as _, WeakEntity, canvas, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::PeoplePlace;

use super::call_view::CallView;

/// A tile lower than this has room for one button and no words.
const LOW_TILE: f32 = 112.;

impl CallView {
    /// The tiles, each at its place.
    fn placed(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let area = self.area.get();
        let (w, h) = (f32::from(area.width), f32::from(area.height));
        if w <= 0. || h <= 0. {
            return Vec::new();
        }
        let layout = self.grid(cx).layout(w, h);
        let mut out: Vec<AnyElement> = Vec::new();
        for (key, rect) in layout.tiles {
            out.push(
                div()
                    .absolute()
                    .left(px(rect.x))
                    .top(px(rect.y))
                    .w(px(rect.width))
                    .h(px(rect.height))
                    .child(self.tile(key, rect.height < LOW_TILE, None, cx))
                    .into_any_element(),
            );
        }
        match layout.people {
            PeoplePlace::Hidden => {}
            PeoplePlace::Cards => out.push(self.people_cards(cx)),
            PeoplePlace::Strip { area, side } => out.push(self.people_strip(area, side, cx)),
        }
        out
    }

    /// The width of the space for the tiles; 0 before the first frame.
    pub(crate) fn width(&self) -> f32 {
        f32::from(self.area.get().width)
    }

    /// Whether the strip with the people can show now (the People button).
    pub(crate) fn strip_works(&self, cx: &App) -> bool {
        let area = self.area.get();
        let (w, h) = (f32::from(area.width), f32::from(area.height));
        w > 0. && h > 0. && self.grid(cx).layout(w, h).strip_works
    }

    /// The space for the tiles, which reports its size.
    pub(super) fn stage(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let (area, me) = (Rc::clone(&self.area), cx.entity().downgrade());
        let tiles = self.placed(cx);
        let alone = self.grid(cx).people().len() == 1 && self.grid(cx).videos().next().is_none();
        div()
            .debug_selector(|| "call-tiles".into())
            .relative()
            .flex_1()
            .min_h_0()
            .mx(px(10.))
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, cx| report(&area, bounds.size, &me, cx),
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .children(tiles)
            .when(alone, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(t.space.s4)
                        .w_full()
                        .text_center()
                        .text_size(t.text.sm)
                        .text_color(t.colors.text_muted)
                        .child(Text::new(Key::CallAlone).resolve()),
                )
            })
    }
}

/// Keeps the space for the tiles; another size draws them again.
fn report(
    area: &Rc<Cell<Size<Pixels>>>,
    size: Size<Pixels>,
    view: &WeakEntity<CallView>,
    cx: &mut App,
) {
    if area.replace(size) != size {
        let view = view.clone();
        cx.defer(move |cx| drop(view.update(cx, |_, cx| cx.notify())));
    }
}
