//! The height of the panel of a DM's call: what the user chose stays for the
//! next panel.

use std::time::Duration;

use gpui::{Modifiers, MouseButton};
use owncord_client::types::{RosterCounts, UserId, VoiceStateRow};

use super::*;

const DM: i64 = 60;

impl Open {
    /// This user and ann are in the call of their DM, which the main pane
    /// shows.
    fn in_dm(cx: &mut TestAppContext) -> Self {
        let mut o = in_call(cx, size(px(1440.), px(900.)));
        let roster = [1, 2].map(|n| VoiceStateRow {
            channel_id: ch(DM),
            user_id: UserId::new(n).unwrap(),
            muted: false,
            deafened: false,
            server_muted: false,
            server_deafened: false,
            camera: false,
            screenshare: false,
        });
        let roster = DeltaKind::VoiceRosterChanged {
            roster: roster.into(),
            counts: RosterCounts::default(),
        };
        o.vcx.update(|_, cx| {
            let dms = vec![fixtures::dm(DM, "ann", 2, "hello")];
            fixtures::set_dms(&o.models, session(), dms, cx);
            let navigator = o.models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                n.open_channel(session(), ch(DM));
                cx.notify();
            });
            let group = DeltaGroup::new(session(), Rev(61), vec![roster]);
            o.models.update(cx, |m, cx| m.apply_group(group, cx));
            fixtures::call_in(&o.models, session(), DM, Duration::ZERO, cx);
        });
        o.vcx.run_until_parked();
        o
    }

    fn height(&mut self) -> f32 {
        f32::from(bounds(&mut self.vcx, "call-panel").size.height)
    }

    fn drag_edge(&mut self, by: f32) {
        let from = bounds(&mut self.vcx, "call-resize").center();
        let to = point(from.x, from.y + px(by));
        let none = Modifiers::none();
        self.vcx.simulate_mouse_down(from, MouseButton::Left, none);
        self.vcx.run_until_parked();
        self.vcx.simulate_mouse_move(to, MouseButton::Left, none);
        self.vcx.run_until_parked();
        self.vcx.simulate_mouse_up(to, MouseButton::Left, none);
        self.vcx.run_until_parked();
    }

    fn kept(&self) -> Option<u32> {
        self.pressed.dm_height.get()
    }
}

#[gpui::test]
fn the_height_is_kept_for_the_next_panel(cx: &mut TestAppContext) {
    let mut o = Open::in_dm(cx);
    let own = o.height();
    o.drag_edge(0.);
    assert_eq!(o.kept(), None, "a press that never moved");
    o.drag_edge(60.);
    let dragged = o.height();
    assert!((dragged - own - 60.).abs() <= 1., "{own} {dragged}");
    let kept = o.kept().expect("kept");

    // The next start.
    let mut next = Open::in_dm(cx);
    assert!((next.height() - own).abs() < 0.1);
    next.choose(CallViewChoices {
        dm_height: kept,
        ..CallViewChoices::default()
    });
    assert!((next.height() - dragged).abs() <= 0.5);

    // The arrow keys keep it as well, and Home and a double click clear it.
    next.vcx.simulate_keystrokes("up");
    assert_eq!(next.kept(), None, "without the focus");
    let grip = bounds(&mut next.vcx, "call-resize").center();
    next.vcx.simulate_click(grip, Modifiers::none());
    next.vcx.simulate_keystrokes("up");
    assert_eq!(next.kept(), Some(kept - 24));
    next.vcx.simulate_keystrokes("home");
    assert_eq!(next.kept(), Some(0));
    assert!((next.height() - own).abs() < 0.1);
    next.drag_edge(60.);
    assert_ne!(next.kept(), Some(0));
    let at = bounds(&mut next.vcx, "call-resize").center();
    next.vcx.simulate_event(gpui::MouseDownEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    next.vcx.run_until_parked();
    assert_eq!(next.kept(), Some(0));
    assert!((next.height() - own).abs() < 0.1);
}

/// Edge case: what is kept is what was drawn, not where the pointer went.
#[gpui::test]
fn a_height_the_window_has_no_room_for_is_not_kept(cx: &mut TestAppContext) {
    let mut o = Open::in_dm(cx);
    o.drag_edge(5_000.);
    let most = o.height();
    assert!(most < 900.);
    assert_eq!(o.kept(), Some(most.round() as u32));
}
