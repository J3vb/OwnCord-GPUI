//! What a moderator does to a member outside a report, and what the owner
//! does to the server, as the others see it.

use owncord_client::invites::InviteCall;
use owncord_client::member_actions::{Ban, MemberApi, Purge};
use owncord_client::moderation::{ActionKind, ModerationError};
use owncord_client::standing::StandingApi;
use owncord_client::{RegisterStep, Registration, register, sign_in};
use owncord_core::TerminalReason;
use owncord_proto::payloads::UserStatus;
use owncord_proto::{RestErrorCode, RoleId, UserId};
use owncord_transport::TransportError;
use serde_json::Value;

use super::actions::{say, seen};
use super::moderation::{Cast, deleted, ended, holds};
use crate::harness::{Device, PASSWORD, password_sign_in};

/// The nickname of `user` as `device` sees it.
fn nickname(device: &Device, user: UserId) -> Option<&str> {
    device.view.members.get(&user)?.display_name.as_deref()
}

/// Until the others see dave online: a server before 3.1.1 tells them of who
/// connected up to 300 ms later, also when a ban came in between, and then
/// they have the banned member back (G-1061).
async fn dave_signs_in_again(cast: &mut Cast) {
    let again = cast.world.device("dave").await.0;
    std::mem::replace(&mut cast.dave, again).shutdown().await;
    let id = cast.dave_id;
    let online = |d: &Device| {
        let presence = d.view.presence.get(&id);
        presence.is_some_and(|p| p.status == UserStatus::Online)
    };
    seen(&mut cast.alice, "dave online", online).await;
}

/// A nickname set and taken away, messages cleared out, and a sign-out.
async fn renamed_cleared_and_signed_out(cast: &mut Cast) {
    let general = cast.world.seeded.general;
    let (bob_id, dave_id) = (cast.bob_id, cast.dave_id);
    let Cast {
        bob, alice, dave, ..
    } = cast;

    let name = "Dave the Loud".to_owned();
    let refused = alice.members().rename(dave_id, Some(name.clone())).await;
    assert_eq!(refused, Err(ModerationError::Forbidden));
    for name in [Some(name), None] {
        let renamed = bob.members().rename(dave_id, name.clone()).await;
        renamed.unwrap();
        seen(alice, "the nickname", |d| {
            nickname(d, dave_id) == name.as_deref()
        })
        .await;
    }

    let mut said = Vec::new();
    for text in ["one", "two", "three"] {
        said.push(say(dave, general, text).await);
    }
    alice.wait_delivered(general, "three").await;
    let refused = alice.members().purge(general, 2).await;
    assert_eq!(refused, Err(ModerationError::Forbidden));
    assert_eq!(bob.members().purge(general, 2).await, Ok(2));
    deleted(alice, general, said[2]).await;
    assert_eq!(alice.ids(general), [said[0].get()], "the newest two");

    let refused = bob.members().sign_out(bob_id).await;
    assert_eq!(refused, Err(ModerationError::Invalid), "not oneself");
    bob.members().sign_out(dave_id).await.unwrap();
    assert_eq!(ended(dave).await, TerminalReason::AuthFailed);
    dave_signs_in_again(cast).await;
}

/// A ban for a day that takes the messages along, its end, and one for good
/// that leaves them.
async fn banned_and_back(cast: &mut Cast) {
    let general = cast.world.seeded.general;
    let dave_id = cast.dave_id;
    let t = cast.world.server.transport(cast.world.server.port).await;
    let Cast {
        bob, alice, dave, ..
    } = cast;
    let shown = |d: &Device| d.view.members.contains_key(&dave_id);

    let last = say(dave, general, "you cannot stop me").await;
    alice.wait_delivered(general, "you cannot stop me").await;
    let day = Ban {
        reason: "spam".to_owned(),
        hours: Some(24),
        delete_seconds: 3600,
    };
    let refused = alice.members().ban(dave_id, day.clone()).await;
    assert_eq!(refused, Err(ModerationError::Forbidden));
    let both = Purge {
        deleted: 2,
        complete: true,
    };
    assert_eq!(bob.members().ban(dave_id, day).await, Ok(Some(both)));
    assert_eq!(ended(dave).await, TerminalReason::Banned);
    seen(alice, "dave gone", |d| !shown(d)).await;
    deleted(alice, general, last).await;
    assert!(alice.ids(general).is_empty());
    let banned = bob.members().banned().await.unwrap();
    assert_eq!(banned.len(), 1);
    assert_eq!(banned[0].id, dave_id);
    assert_eq!(banned[0].ban_reason, "spam");
    let until: jiff::Timestamp = banned[0].ban_expires.as_ref().unwrap().0.parse().unwrap();
    let hours = (until.as_second() - jiff::Timestamp::now().as_second()) / 3600;
    assert!((23..=24).contains(&hours), "{hours} hours");
    let refused = sign_in(t.clone(), "dave".into(), PASSWORD.into()).await;
    let refused = refused.unwrap_err().error;
    assert!(
        matches!(refused, TransportError::Http { status: 403, .. }),
        "{refused:?}"
    );

    bob.members().unban(dave_id).await.unwrap();
    assert!(bob.members().banned().await.unwrap().is_empty());
    seen(alice, "dave a member again", shown).await;
    dave_signs_in_again(cast).await;
    let Cast {
        bob, alice, dave, ..
    } = cast;
    let history = dave.own().history().await.unwrap();
    let ban = history.iter().find(|a| a.kind == ActionKind::Ban);
    assert_eq!(ban.unwrap().reason, "spam");

    let kept = say(dave, general, "back again").await;
    alice.wait_delivered(general, "back again").await;
    let good = Ban {
        reason: String::new(),
        hours: None,
        delete_seconds: 0,
    };
    assert_eq!(bob.members().ban(dave_id, good).await, Ok(None));
    seen(alice, "dave gone again", |d| !shown(d)).await;
    let banned = bob.members().banned().await.unwrap();
    assert_eq!(banned[0].ban_expires, None);
    assert_eq!(banned[0].ban_reason, "");
    assert_eq!(alice.ids(general), [kept.get()]);
}

/// A moderator loses the role, and with it the rights.
async fn no_longer_a_moderator(cast: &mut Cast) {
    let (bob_id, dave_id, moderator) = (cast.bob_id, cast.dave_id, cast.moderator);
    let Cast {
        owner, bob, alice, ..
    } = cast;

    let refused = bob.members().set_role(dave_id, moderator, true).await;
    assert_eq!(refused, Err(ModerationError::Forbidden));
    let taken = owner.members().set_role(bob_id, moderator, false).await;
    taken.unwrap();
    seen(alice, "bob a member", |d| !holds(d, bob_id, moderator)).await;
    let refused = bob.members().banned().await;
    assert_eq!(refused, Err(ModerationError::Forbidden));
    let last: Vec<RoleId> = alice.view.members[&bob_id].role_ids.to_vec();
    assert_eq!(last.len(), 1);
    let refused = owner.members().set_role(bob_id, last[0], false).await;
    assert_eq!(refused, Err(ModerationError::Changed), "the last role");
}

/// A lockdown keeps new accounts out for an hour, and lets them in once it is
/// turned off.
async fn locked_down(cast: &mut Cast) {
    let t = cast.world.server.transport(cast.world.server.port).await;
    let token = password_sign_in(&t, "owner").await;
    let Cast { owner, alice, .. } = cast;
    let invites = owner.h().invites(owner.sid()).unwrap();
    let new = InviteCall::Create {
        hours: 1,
        max_uses: 1,
    };
    let invite = invites.run(new).await.unwrap().remove(0);
    let nora = Registration {
        username: "nora".to_owned(),
        password: PASSWORD.into(),
        invite: Some(invite.code.as_str().into()),
    };

    let refused = alice.members().lock_down().await;
    assert_eq!(refused, Err(ModerationError::Forbidden));
    owner.members().lock_down().await.unwrap();
    let refused = register(t.clone(), nora.clone()).await.unwrap_err();
    assert!(
        matches!(
            refused.error,
            TransportError::Http {
                status: 403,
                api_code: Some(RestErrorCode::RegistrationPaused)
            }
        ),
        "{refused:?}"
    );
    // The client only turns it on: how long it lasts, and its end, by hand.
    let path = "/api/v1/server/lockdown";
    let state = t.get(path, Some(&token), None).await.unwrap();
    let state: Value = serde_json::from_slice(&state).unwrap();
    assert_eq!(state["active"], true);
    let until: jiff::Timestamp = state["until"].as_str().unwrap().parse().unwrap();
    let left = until.as_second() - jiff::Timestamp::now().as_second();
    assert!((3_500..=3_600).contains(&left), "{left} s");
    t.delete(path, Some(&token), None).await.unwrap();
    let step = register(t, nora).await.unwrap();
    assert!(matches!(step, RegisterStep::SignedIn(_)), "{step:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn what_a_moderator_does_to_a_member() {
    let mut cast = Cast::start().await;
    renamed_cleared_and_signed_out(&mut cast).await;
    banned_and_back(&mut cast).await;
    no_longer_a_moderator(&mut cast).await;
    locked_down(&mut cast).await;
    cast.end().await;
}
