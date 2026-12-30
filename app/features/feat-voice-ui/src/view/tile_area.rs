//! The space for the tiles: its size, and each tile at its place.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Size, Styled as _, WeakEntity, canvas, div, px,
};
use owncord_viewmodel::{PeoplePlace, TileKey};

use super::call_view::CallView;
use super::tile::{Room, Seat};

impl CallView {
    /// The tiles, each at its place.
    fn placed(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let area = self.area.get();
        let (w, h) = (f32::from(area.width), f32::from(area.height));
        if w <= 0. || h <= 0. {
            return Vec::new();
        }
        let grid = self.grid(cx);
        let layout = grid.layout(w, h);
        let stage = grid.stage().filter(|_| layout.staged).map(TileKey::Video);
        let mut out: Vec<AnyElement> = Vec::new();
        for (key, rect) in layout.tiles {
            let room = Room {
                seat: match stage {
                    None => Seat::Grid,
                    Some(on) if on == key => Seat::Stage,
                    Some(_) => Seat::Row,
                },
                width: rect.width,
                height: rect.height,
            };
            out.push(
                div()
                    .absolute()
                    .left(px(rect.x))
                    .top(px(rect.y))
                    .w(px(rect.width))
                    .h(px(rect.height))
                    .child(self.tile(key, room, None, cx))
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
        let (area, me) = (Rc::clone(&self.area), cx.entity().downgrade());
        let tiles = self.placed(cx);
        div()
            .debug_selector(|| "call-tiles".into())
            .relative()
            .flex_1()
            .min_h_0()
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
