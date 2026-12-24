//! The call in a window that nobody can see.

use gpui::WindowVisibility;

use super::*;

/// A window on another virtual desktop is drawn when something in the call
/// changes; that asks for no pictures.
#[gpui::test]
fn a_hidden_window_asks_for_no_video(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    let wanted = |c: &mut Call| {
        c.vcx.run_until_parked();
        let wanted = c.pictures.stage().wanted(session());
        wanted.values().filter(|v| v.is_some()).count()
    };
    assert!(wanted(&mut c) > 0);
    c.vcx.simulate_visibility_change(WindowVisibility::Hidden);
    assert_eq!(wanted(&mut c), 0);
    // Somebody comes.
    c.vcx.update(|_, cx| {
        fixtures::lounge(&c.models, session(), 6, &[2, 4], &[3], cx);
    });
    assert_eq!(wanted(&mut c), 0);
    c.vcx.simulate_visibility_change(WindowVisibility::Visible);
    assert!(wanted(&mut c) > 0);
}
