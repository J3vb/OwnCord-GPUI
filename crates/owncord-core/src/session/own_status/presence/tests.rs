//! Tests of the viewer's own status.

use super::*;

use UserStatus::{Dnd, Idle, Invisible, Online};

fn change(status: Option<UserStatus>, custom: Option<&str>) -> PresenceChange {
    PresenceChange {
        status,
        custom_status: custom.map(str::to_owned),
        ..PresenceChange::default()
    }
}

fn frame(status: UserStatus, custom: Option<&str>) -> PresenceUpdate {
    PresenceUpdate {
        status,
        custom_status: custom.map(str::to_owned),
        custom_status_expires_in: None,
    }
}

fn id(n: u8) -> RequestId {
    RequestId::from_random_bytes([n; 16])
}

/// A signed-in sender; the account's status is `status`.
fn signed_in(status: UserStatus) -> PresenceOut {
    let mut p = PresenceOut::default();
    p.signed_in(Some(status));
    p
}

/// Takes the due frame and records it as sent.
fn send(p: &mut PresenceOut, n: u8, now: Instant) -> Option<PresenceUpdate> {
    let (w, f) = p.take_due(now, 0)?;
    p.sent(id(n), w, f.status, now);
    Some(f)
}

#[test]
fn changes_inside_one_window_merge_and_go_out_once() {
    let t0 = Instant::now();
    let mut p = signed_in(Online);
    assert_eq!(p.due_at(t0), None);
    p.set(change(Some(Idle), None));
    assert_eq!(p.own(), Some(Idle), "shown at once");
    assert_eq!(send(&mut p, 1, t0), Some(frame(Idle, None)));
    // Do Not Disturb, then a custom status, inside the window: neither
    // undoes the other.
    p.set(change(Some(Dnd), None));
    p.set(change(None, Some("lunch")));
    assert_eq!(send(&mut p, 2, t0 + Duration::from_secs(5)), None);
    assert_eq!(p.due_at(t0), Some(t0 + PRESENCE_GAP));
    assert_eq!(
        send(&mut p, 2, t0 + PRESENCE_GAP),
        Some(frame(Dnd, Some("lunch")))
    );
    // A custom status alone keeps the status in force.
    let t1 = t0 + PRESENCE_GAP * 2;
    p.set(change(None, Some("")));
    assert_eq!(send(&mut p, 3, t1), Some(frame(Dnd, Some(""))));
}

#[test]
fn a_custom_status_goes_with_the_status_another_device_chose() {
    let t0 = Instant::now();
    let mut p = signed_in(Online);
    p.set(change(Some(Online), None));
    send(&mut p, 1, t0);
    p.heard(Online, t0);
    p.heard(Invisible, t0);
    p.set(change(None, Some("brb")));
    assert_eq!(
        send(&mut p, 2, t0 + PRESENCE_GAP),
        Some(frame(Invisible, Some("brb")))
    );
}

#[test]
fn a_write_the_writer_refused_waits_a_second_not_a_window() {
    let t0 = Instant::now();
    let mut p = signed_in(Online);
    p.set(change(Some(Dnd), None));
    let (w, _) = p.take_due(t0, 0).unwrap();
    p.unsent(w, t0);
    assert_eq!(p.due_at(t0), Some(t0 + PRESENCE_RETRY), "no spin");
    assert!(p.take_due(t0, 0).is_none());
    assert_eq!(send(&mut p, 1, t0 + PRESENCE_RETRY), Some(frame(Dnd, None)));
}

#[test]
fn a_rate_limited_frame_waits_again_behind_a_newer_change() {
    let t0 = Instant::now();
    let mut p = signed_in(Online);
    p.set(change(Some(Dnd), Some("focus")));
    send(&mut p, 1, t0);
    assert!(
        p.refused(id(2), Some(WsErrorCode::RateLimited), t0)
            .is_none(),
        "not ours"
    );
    let later = t0 + Duration::from_secs(1);
    let queued = p.refused(id(1), Some(WsErrorCode::RateLimited), later);
    assert_eq!(queued, Some(false), "not lost");
    assert_eq!(p.due_at(later), Some(later + PRESENCE_GAP));
    // A newer status waiting wins; the refused frame lends its custom
    // status.
    p.set(change(Some(Online), None));
    assert_eq!(
        send(&mut p, 3, later + PRESENCE_GAP),
        Some(frame(Online, Some("focus")))
    );
    // Any other refusal is final: the server's status shows again.
    p.set(change(Some(Invisible), None));
    send(&mut p, 4, later + PRESENCE_GAP * 2);
    assert!(
        p.refused(id(4), Some(WsErrorCode::BadRequest), later)
            .is_some()
    );
    assert_eq!(p.due_at(later), None);
    assert_eq!(p.own(), Some(Online));
}

#[test]
fn auto_idle_moves_only_its_own_status() {
    let t0 = Instant::now();
    let mut p = PresenceOut::default();
    assert!(!p.away(true), "nothing moves before the server's word");
    p.signed_in(Some(Online));
    assert!(p.away(true));
    assert!(!p.away(true), "repeat is a no-op");
    assert_eq!(send(&mut p, 1, t0), Some(frame(Idle, None)));
    // Coming back undoes our Idle, answered or not.
    assert!(p.away(false));
    assert_eq!(
        send(&mut p, 2, t0 + PRESENCE_GAP),
        Some(frame(Online, None))
    );
    // Do Not Disturb is never made idle.
    p.set(change(Some(Dnd), None));
    assert!(!p.away(true));
    // A manual pick while auto-idle ends the claim: coming back leaves it.
    let mut p = signed_in(Online);
    assert!(p.away(true));
    p.set(change(Some(Idle), None));
    assert!(!p.away(false));
    assert_eq!(p.own(), Some(Idle));
}

/// Another device chose Do Not Disturb while this one was auto-idle:
/// coming back does not undo it, and no automatic frame, waiting or on
/// its way, goes out over it.
#[test]
fn an_automatic_status_gives_way_to_one_chosen_on_another_device() {
    let t0 = Instant::now();
    let mut p = signed_in(Online);
    assert!(p.away(true));
    send(&mut p, 1, t0);
    p.heard(Dnd, t0);
    assert_eq!(p.own(), Some(Dnd));
    // Its change spent the budget, so ours was refused.
    p.refused(id(1), Some(WsErrorCode::RateLimited), t0);
    assert!(!p.away(false));
    assert!(!p.away(true));
    assert_eq!(p.due_at(t0), None);
    // Still waiting behind a custom status: only the text goes.
    let mut p = signed_in(Online);
    p.set(change(None, Some("lunch")));
    send(&mut p, 1, t0);
    assert!(p.away(true));
    p.set(change(None, Some("back soon")));
    p.heard(Dnd, t0);
    assert_eq!(
        send(&mut p, 2, t0 + PRESENCE_GAP),
        Some(frame(Dnd, Some("back soon")))
    );
}

/// Our Idle was answered; an Online chosen elsewhere goes idle here
/// again while the user stays away.
#[test]
fn an_online_set_elsewhere_after_our_idle_goes_idle_again() {
    let t0 = Instant::now();
    let mut p = signed_in(Online);
    assert!(p.away(true));
    send(&mut p, 1, t0);
    p.heard(Idle, t0);
    p.heard(Online, t0);
    assert_eq!(p.own(), Some(Online));
    assert!(p.away(true));
}

#[test]
fn only_a_frame_without_an_answer_goes_again_after_a_drop() {
    let t0 = Instant::now();
    let mut p = signed_in(Online);
    p.set(change(Some(Dnd), None));
    send(&mut p, 1, t0);
    p.set(change(None, Some("away")));
    p.connection_lost(t0);
    p.signed_in(Some(Online));
    assert_eq!(p.own(), Some(Dnd), "the server never got it");
    assert_eq!(
        send(&mut p, 2, t0 + PRESENCE_GAP),
        Some(frame(Dnd, Some("away")))
    );
    // Answered: another device's later choice stands after a reconnect.
    p.heard(Dnd, t0 + PRESENCE_GAP);
    p.connection_lost(t0 + PRESENCE_GAP);
    p.signed_in(Some(Invisible));
    assert_eq!(p.own(), Some(Invisible));
    assert_eq!(p.due_at(t0), None);
    // It got there, only the answer was lost: nothing goes again.
    p.set(change(Some(Online), None));
    send(&mut p, 3, t0 + PRESENCE_GAP * 2);
    p.connection_lost(t0 + PRESENCE_GAP * 2);
    p.signed_in(Some(Online));
    assert_eq!(p.due_at(t0), None);
}

/// While a change is on its way a frame with the older status does not
/// flip the bar back; if no answer comes, the server's word counts.
#[test]
fn an_older_status_does_not_flip_a_change_on_its_way() {
    let t0 = Instant::now();
    let mut p = signed_in(Dnd);
    p.set(change(Some(Online), None));
    send(&mut p, 1, t0);
    p.heard(Dnd, t0);
    assert_eq!(p.own(), Some(Online));
    p.heard(Online, t0);
    assert_eq!(p.own(), Some(Online));
    // An Idle hidden by another device that is active: the server says
    // Online meanwhile and never answers.
    p.set(change(Some(Idle), None));
    let t1 = t0 + PRESENCE_GAP;
    send(&mut p, 2, t1);
    p.heard(Online, t1);
    assert_eq!(p.own(), Some(Idle));
    assert_eq!(p.due_at(t1), Some(t1 + PRESENCE_GAP));
    assert!(p.take_due(t1 + PRESENCE_GAP, 0).is_none());
    assert_eq!(p.own(), Some(Online));
    assert_eq!(p.due_at(t1 + PRESENCE_GAP), None);
}

/// The app closed while automatically idle: the server still says Idle
/// at the next start. One chosen here stays.
#[test]
fn an_idle_left_from_an_earlier_run_ends_unless_it_was_chosen() {
    let t0 = Instant::now();
    let mut p = PresenceOut::new(false, None);
    p.signed_in(Some(Idle));
    assert_eq!(p.own(), Some(Idle));
    assert!(p.away(false));
    assert_eq!(send(&mut p, 1, t0), Some(frame(Online, None)));

    let mut p = PresenceOut::new(true, None);
    p.signed_in(Some(Idle));
    assert!(!p.away(false));
    assert!(p.idle_chosen());
    // Known to be here: a reconnect needs no new report.
    let mut p = signed_in(Online);
    p.away(false);
    p.connection_lost(t0);
    p.signed_in(Some(Idle));
    assert_eq!(p.own(), Some(Online));
    // A choice made elsewhere ends the remembered one.
    let mut p = PresenceOut::new(true, None);
    p.signed_in(Some(Online));
    assert!(!p.idle_chosen());
}

const HOUR: i64 = 3_600_000;

fn for_a_while(status: UserStatus, until_ms: i64) -> PresenceChange {
    PresenceChange {
        status: Some(status),
        until_ms: Some(until_ms),
        ..PresenceChange::default()
    }
}

/// A status for an hour becomes Online after it, also when the app was
/// closed at that moment, and a sleeping PC is noticed within a minute.
#[test]
fn a_status_for_a_while_goes_back_to_online() {
    let t0 = Instant::now();
    let mut p = signed_in(Online);
    p.set(for_a_while(Dnd, HOUR));
    send(&mut p, 1, t0);
    p.heard(Dnd, t0);
    assert_eq!(p.timer(), StatusTimer::new(Dnd, HOUR));
    assert_eq!(p.timer_at(t0, 0), Some(t0 + TIMER_LOOK));
    assert_eq!(p.timer_at(t0, HOUR + 5), Some(t0));
    p.end_timer(HOUR - 1);
    assert_eq!(p.own(), Some(Dnd));
    p.end_timer(HOUR);
    assert_eq!((p.own(), p.timer()), (Some(Online), None));
    assert_eq!(
        send(&mut p, 2, t0 + PRESENCE_GAP),
        Some(frame(Online, None))
    );

    let mut p = PresenceOut::new(false, StatusTimer::new(Invisible, HOUR));
    assert_eq!(p.timer_at(t0, HOUR), None, "not before the server's word");
    p.signed_in(Some(Invisible));
    p.end_timer(HOUR);
    assert_eq!(send(&mut p, 1, t0), Some(frame(Online, None)));
}

/// Whatever status comes in between, from here or from another device,
/// ends the timer.
#[test]
fn a_later_status_ends_the_timer() {
    let t0 = Instant::now();
    let timed = || {
        let mut p = signed_in(Online);
        p.set(for_a_while(Dnd, HOUR));
        send(&mut p, 1, t0);
        p.heard(Dnd, t0);
        p
    };
    let mut p = timed();
    p.set(change(Some(Dnd), None));
    assert_eq!(p.timer(), None, "chosen again without an end");
    let mut p = timed();
    p.heard(Invisible, t0);
    assert_eq!(p.timer(), None, "another device");
    let mut p = timed();
    p.connection_lost(t0);
    p.signed_in(Some(Idle));
    assert_eq!(p.timer(), None, "another device while away");
    let mut p = timed();
    p.set(change(None, Some("lunch")));
    assert!(p.timer().is_some(), "a custom status leaves it");
}

/// The server refuses the new status: the old one is back, with its end.
#[test]
fn a_refused_status_gives_the_timer_back() {
    let t0 = Instant::now();
    let mut p = signed_in(Online);
    p.set(for_a_while(Dnd, HOUR));
    send(&mut p, 1, t0);
    p.heard(Dnd, t0);
    p.set(for_a_while(Invisible, 2 * HOUR));
    send(&mut p, 2, t0 + PRESENCE_GAP);
    p.refused(id(2), Some(WsErrorCode::BadRequest), t0);
    assert_eq!(p.own(), Some(Dnd));
    assert_eq!(p.timer(), StatusTimer::new(Dnd, HOUR));
    // Over the budget is no refusal: it waits, and counts already.
    p.set(for_a_while(Idle, 3 * HOUR));
    send(&mut p, 3, t0 + PRESENCE_GAP * 2);
    p.refused(id(3), Some(WsErrorCode::RateLimited), t0);
    assert_eq!(p.timer(), StatusTimer::new(Idle, 3 * HOUR));
}

/// The end of a custom status goes out as the seconds left, inside what
/// the server takes, and is known for that text alone.
#[test]
fn a_custom_status_clears_at_its_time() {
    let t0 = Instant::now();
    let clears = |text: &str, at| PresenceChange {
        custom_status: Some(text.to_owned()),
        clear_at_ms: Some(at),
        ..PresenceChange::default()
    };
    let seconds = |at: i64, now_ms: i64, text: &str| {
        let mut p = signed_in(Online);
        p.set(clears(text, at));
        let (_, f) = p.take_due(t0, now_ms).unwrap();
        f.custom_status_expires_in
    };
    assert_eq!(seconds(HOUR, 500, "lunch"), Some(3600));
    assert_eq!(seconds(HOUR, HOUR, "lunch"), Some(60), "it waited long");
    assert_eq!(seconds(HOUR * 1000, 0, "lunch"), Some(604_800));
    assert_eq!(seconds(HOUR, 0, ""), None, "nothing to clear");

    let mut p = signed_in(Online);
    p.clears(Some("lunch".into()), Some(HOUR));
    assert_eq!(p.clears_at(Some("lunch")), Some(HOUR));
    assert_eq!(p.clears_at(Some("tea")), None);
    p.set(clears("tea", 2 * HOUR));
    send(&mut p, 1, t0);
    assert_eq!(p.clears_at(Some("tea")), Some(2 * HOUR));
    p.refused(id(1), Some(WsErrorCode::BadRequest), t0);
    assert_eq!(p.clears_at(Some("lunch")), Some(HOUR), "still the old one");
}
