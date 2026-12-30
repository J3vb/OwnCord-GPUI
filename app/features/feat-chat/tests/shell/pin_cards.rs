//! What the cards of the pinned messages let a reader do, and how their list
//! says that it loads or did not come (UI-29).

use super::*;

/// The shell with one pinned message that says `text`, and its list open.
fn with_pin(cx: &mut TestAppContext, text: &str) -> (Rc<Sent>, VisualTestContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| owncord_services::init_trusted_sites(Arc::default(), cx));
    *sent.pins.borrow_mut() = fixtures::messages_with(fixtures::GENERAL, &[text]).to_vec();
    click(&mut vcx, "toggle-pins");
    (sent, vcx)
}

/// Where the first word of the card's text is.
fn text(vcx: &mut VisualTestContext) -> gpui::Point<Pixels> {
    let card = bounds(vcx, "pin-card-0");
    // Right of the picture, under the name.
    point(card.left() + px(70.), card.bottom() - px(20.))
}

fn click_at(vcx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    vcx.simulate_click(at, Modifiers::none());
    vcx.run_until_parked();
}

#[gpui::test]
fn a_link_in_a_pin_opens(cx: &mut TestAppContext) {
    let (_, mut vcx) = with_pin(cx, "https://example.org/rules");
    let at = text(&mut vcx);
    click_at(&mut vcx, at);
    let opened = vcx.opened_url();
    assert_eq!(opened.as_deref(), Some("https://example.org/rules"));
    bounds(&mut vcx, "pins-panel");
}

/// A spoiler opens on the first click; what it hid takes the next one.
#[gpui::test]
fn a_spoiler_in_a_pin_opens_and_stays_open(cx: &mut TestAppContext) {
    let (_, mut vcx) = with_pin(cx, "||https://example.org/end||");
    let at = text(&mut vcx);
    click_at(&mut vcx, at);
    assert_eq!(vcx.opened_url(), None, "the first click uncovers it");
    click_at(&mut vcx, at);
    let opened = vcx.opened_url();
    assert_eq!(opened.as_deref(), Some("https://example.org/end"));
}

/// The list says that it loads; one that did not come can be read again.
#[gpui::test]
fn pins_that_did_not_load_can_be_read_again(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    *sent.pins.borrow_mut() = vec![pinned(3)];
    sent.pin_failures.set(1);
    sent.pin_wait.set(Duration::from_secs(1));
    click(&mut vcx, "toggle-pins");
    bounds(&mut vcx, "pins-loading");
    vcx.executor().advance_clock(Duration::from_secs(2));
    vcx.run_until_parked();
    bounds(&mut vcx, "pins-failed");
    assert!(vcx.debug_bounds("pins-loading").is_none());

    click(&mut vcx, "pins-retry");
    bounds(&mut vcx, "pins-loading");
    vcx.executor().advance_clock(Duration::from_secs(2));
    vcx.run_until_parked();
    bounds(&mut vcx, "pin-card-0");
    assert_eq!(sent.pin_reads.get(), 2);
}
