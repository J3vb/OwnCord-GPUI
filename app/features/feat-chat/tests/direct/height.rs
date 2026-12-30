//! The Direct panel is as tall as what it lists, up to the room above the
//! bar.

use gpui::{TestAppContext, px, size};

use super::open;

#[gpui::test]
fn the_panel_is_as_tall_as_its_list(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.click("direct-button");
    let short = r.bounds("direct-panel").size.height;
    assert!(short < px(200.), "{short:?}");
    assert!(r.drawn("direct-row-0"));
}

#[gpui::test]
fn a_long_list_stops_at_the_room_above_the_bar(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 100);
    r.click("direct-button");
    let panel = r.bounds("direct-panel");
    assert!(panel.top() >= px(0.) && panel.size.height > px(500.));
    assert!(panel.contains(&r.bounds("direct-row-5").center()));
}
