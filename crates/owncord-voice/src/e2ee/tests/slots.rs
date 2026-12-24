//! Key slots: when a staged key is sent with (`e2eeWorker.test.ts`).

use zeroize::Zeroizing;

use super::*;

fn fk(b: u8) -> FrameKey {
    FrameKey(Zeroizing::new(vec![b]))
}

fn staged(slot: KeySlot) -> Placement {
    Placement { slot, stage: true }
}

fn slot_log(out: &[Action]) -> Vec<String> {
    out.iter()
        .map(|a| match a {
            Action::SetKey {
                slot,
                material,
                send,
            } => format!("set {} {} {}", slot.index(), material.expose()[0], send),
            Action::SendWith(s) => format!("use {}", s.index()),
            _ => String::new(),
        })
        .collect()
}

#[test]
fn a_staged_key_is_sent_with_only_after_the_switch_delay() {
    let mut s = Slots::new();
    let now = t0();
    let mut out = Vec::new();
    s.install(now, fk(4), staged(KeySlot::One), &mut out);
    assert_eq!(slot_log(&out), vec!["set 1 4 false"]);
    out.clear();
    s.tick(now + KEY_SWITCH_DELAY - Duration::from_millis(1), &mut out);
    assert!(out.is_empty());
    s.tick(now + KEY_SWITCH_DELAY, &mut out);
    assert_eq!(slot_log(&out), vec!["use 1"]);
    assert_eq!(s.send_slot(), KeySlot::One);
}

#[test]
fn a_newer_key_before_the_switch_replaces_the_pending_switch() {
    let mut s = Slots::new();
    let now = t0();
    let half = KEY_SWITCH_DELAY / 2;
    let mut out = Vec::new();
    s.install(now, fk(4), staged(KeySlot::One), &mut out);
    s.install(now + half, fk(5), staged(KeySlot::One), &mut out);
    out.clear();
    s.tick(now + KEY_SWITCH_DELAY, &mut out);
    assert!(out.is_empty());
    s.tick(now + half + KEY_SWITCH_DELAY, &mut out);
    assert_eq!(slot_log(&out), vec!["use 1"]);
}

#[test]
fn a_key_staged_into_the_old_slot_catches_up_first() {
    let mut s = Slots::new();
    let now = t0();
    let mut out = Vec::new();
    s.install(now, fk(4), staged(KeySlot::One), &mut out);
    out.clear();
    s.install(now, fk(5), staged(KeySlot::Zero), &mut out);
    assert_eq!(slot_log(&out), vec!["use 1", "set 0 5 false"]);
    assert_eq!(s.send_slot(), KeySlot::One);
    out.clear();
    s.tick(now + KEY_SWITCH_DELAY, &mut out);
    assert_eq!(slot_log(&out), vec!["use 0"]);
}

#[test]
fn staging_into_the_slot_being_sent_on_is_a_switch_at_once() {
    let mut s = Slots::new();
    let now = t0();
    let mut out = Vec::new();
    s.install(now, fk(4), staged(KeySlot::Zero), &mut out);
    s.install(
        now,
        fk(6),
        Placement {
            slot: KeySlot::One,
            stage: false,
        },
        &mut out,
    );
    assert_eq!(slot_log(&out), vec!["set 0 4 true", "set 1 6 true"]);
    assert_eq!(s.send_slot(), KeySlot::One);
    assert_eq!(s.switch_due(), None);
}

#[test]
fn a_new_join_starts_on_slot_zero_with_no_pending_switch() {
    let (mut c, _) = joined_holder(1, &[1, 2]);
    c.m.handle(t0(), Input::Announce(FakePeer::new(2).announce(true, true)));
    let due = join(&c).rotation_due.unwrap();
    c.m.handle(due, Input::Tick);
    assert!(join(&c).slots.switch_due().is_some());
    let out = c.m.handle(
        due,
        Input::JoinStarted {
            role: KeyRole::Holder,
        },
    );
    assert!(matches!(out[0], Action::ClearKeys));
    assert_eq!(set_keys(&out)[0].0, KeySlot::Zero);
    assert_eq!(join(&c).slots.switch_due(), None);
}
