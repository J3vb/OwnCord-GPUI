//! The invite routes.

use owncord_client::invites::{InviteCall, Invites};
use owncord_client::moderation::ModerationError;
use owncord_client::platform::deep_link::invite_input;
use owncord_transport::RestCalls;

use super::actions::World;
use crate::harness::password_sign_in;

/// An invite is made with its terms, listed with who made it, carries a
/// link that names the server, and is gone from the list once it is ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn an_invite_is_made_listed_and_ended() {
    let world = World::start().await;
    let t = world.server.transport(world.server.port).await;
    let calls = async |name| RestCalls::new(t.clone(), password_sign_in(&t, name).await);
    let owner = Invites::new(calls("owner").await);
    let alice = Invites::new(calls("alice").await);
    let new = InviteCall::Create {
        hours: 24,
        max_uses: 5,
    };
    let refused = alice.run(new.clone()).await;
    assert_eq!(refused, Err(ModerationError::Forbidden));
    let made = owner.run(new).await.unwrap().remove(0);
    assert_eq!((made.uses, made.max_uses), (0, Some(5)));
    assert!(made.expires_at.is_some());
    let read = invite_input(&made.link).unwrap();
    assert_eq!(read.code, made.code);
    assert_eq!(read.host.unwrap().as_str(), t.addr().key().as_str());
    assert!(read.cert.is_some());
    assert_eq!(read.cert.map(|c| c.as_str().to_owned()), t.trusted_cert());

    let lasting = InviteCall::Create {
        hours: 0,
        max_uses: 0,
    };
    let lasting = owner.run(lasting).await.unwrap().remove(0);
    assert_eq!((lasting.max_uses, lasting.expires_at), (None, None));

    let listed = |all: &[owncord_client::invites::Invite]| {
        let mine = all.iter().find(|i| i.id == made.id).cloned();
        mine.map(|i| (i.code, i.made_by, i.made_at.is_some()))
    };
    let all = owner.run(InviteCall::List).await.unwrap();
    let want = (made.code.clone(), "owner".to_owned(), true);
    assert_eq!(listed(&all), Some(want));

    let end = InviteCall::Revoke {
        id: made.id,
        code: made.code.clone(),
    };
    assert_eq!(owner.run(end).await, Ok(Vec::new()));
    let all = owner.run(InviteCall::List).await.unwrap();
    assert_eq!(listed(&all), None);
    assert!(all.iter().any(|i| i.id == lasting.id));
}
