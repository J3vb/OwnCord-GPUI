//! Temporary voice rooms (UI-114).

use super::*;
use owncord_client::ChannelError;
use owncord_client::types::{ChannelOp, ChannelRow, DeltaKind, UserId};

const LOUNGE: i64 = 10;

fn shown(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

/// The sample's channels with the lounge changed.
fn lounge(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    change: impl Fn(&mut ChannelRow),
) {
    let mut channels = fixtures::channels().to_vec();
    let row = channels.iter_mut().find(|c| c.id == ch(LOUNGE)).unwrap();
    change(Arc::make_mut(row));
    let channels = channels.into();
    apply(models, vcx, rev, DeltaKind::ChannelTreeChanged { channels });
}

/// The lounge as `owner`'s own room, with room for four.
fn room_of(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rev: u64, owner: UserId) {
    lounge(models, vcx, rev, |c| {
        c.voice.temporary = true;
        c.voice.owner = Some(owner);
        c.voice.max_users = 4;
    });
}

fn me(models: &Entity<ViewModels>, vcx: &VisualTestContext) -> UserId {
    vcx.read_entity(models, |m, cx| m.servers.read(cx).user(session()))
        .unwrap()
}

/// A channel that makes rooms and such a room each have their mark; only
/// the one whose room it is can edit it.
#[gpui::test]
fn rooms_have_marks_and_an_owner(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let offered = |vcx: &mut VisualTestContext| {
        let items = shell.read_with(vcx, |s, cx| s.channel_menu(ch(LOUNGE), cx));
        labels(&items).contains(&"Edit room".into())
    };
    lounge(&models, &mut vcx, 70, |c| c.voice.join_to_create = true);
    assert!(shown(&mut vcx, "room-create-mark"));
    assert!(!shown(&mut vcx, "room-temp-mark"));
    assert!(!offered(&mut vcx));
    room_of(&models, &mut vcx, 71, UserId::new(77).unwrap());
    assert!(shown(&mut vcx, "room-temp-mark"));
    assert!(!offered(&mut vcx), "somebody else's");
    let me = me(&models, &vcx);
    room_of(&models, &mut vcx, 72, me);
    assert!(offered(&mut vcx));
}

/// Only what changed is sent; a refusal keeps the dialog open, and it goes
/// with its room.
#[gpui::test]
fn the_owner_edits_the_room(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let me = me(&models, &vcx);
    room_of(&models, &mut vcx, 70, me);
    let edit = |vcx: &mut VisualTestContext| {
        let items = shell.read_with(vcx, |s, cx| s.channel_menu(ch(LOUNGE), cx));
        choose(vcx, &items, &["Edit room"]);
        assert!(shown(vcx, "edit-room"));
    };
    edit(&mut vcx);
    click(&mut vcx, "edit-room-confirm");
    assert!(!shown(&mut vcx, "edit-room"), "nothing to save");
    assert!(sent.managed.borrow().is_empty());

    edit(&mut vcx);
    vcx.simulate_input("  ");
    click(&mut vcx, "edit-room-confirm");
    assert!(shown(&mut vcx, "edit-room-error"), "a room needs a name");
    vcx.simulate_keystrokes("ctrl-a");
    click(&mut vcx, "edit-room-users");
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("1001");
    click(&mut vcx, "edit-room-confirm");
    assert!(sent.managed.borrow().is_empty());
    click(&mut vcx, "edit-room-cancel");

    edit(&mut vcx);
    vcx.simulate_input("Quiet corner");
    let failed = Err(ChannelError::Failed);
    (sent.manage_answers.borrow_mut()).push_back(failed);
    click(&mut vcx, "edit-room-confirm");
    assert!(shown(&mut vcx, "edit-room-error"));
    click(&mut vcx, "edit-room-users");
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("6");
    vcx.simulate_keystrokes("enter");
    assert!(!shown(&mut vcx, "edit-room"));
    let asked = |max_users| ChannelOp::EditRoom {
        channel: ch(LOUNGE),
        name: Some("Quiet corner".into()),
        max_users,
    };
    assert_eq!(sent.managed.take(), [asked(None), asked(Some(6))]);

    edit(&mut vcx);
    let channel = ch(LOUNGE);
    apply(&models, &mut vcx, 71, DeltaKind::ChannelRemoved { channel });
    assert!(!shown(&mut vcx, "edit-room"));
}
