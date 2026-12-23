//! The channel routes: the viewer's consent for an age-restricted channel,
//! and what a manager changes.

use owncord_client::ChannelError;
use owncord_client::types::{
    ChannelCategory, ChannelChanges, ChannelKind, ChannelOp, ChannelPlace, NewChannel,
};
use owncord_proto::{CategoryId, ChannelId};
use serde_json::json;

use super::actions::{World, seen};
use crate::harness::{Device, Server, password_sign_in, until};

fn agreed(d: &Device, channel: ChannelId) -> bool {
    (d.view.channels.iter()).any(|c| c.id == channel && c.nsfw && c.nsfw_acknowledged)
}

/// A channel a moderator restricts closes at once; it opens again with the
/// viewer's consent, on every device of theirs, until that is withdrawn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn an_age_restricted_channel_asks_first() {
    let world = World::start().await;
    let general = world.seeded.general;
    let (mut alice, _) = world.device("alice").await;
    let (mut second, _) = world.device("alice").await;
    alice.send(general, "before").await;
    alice.wait_delivered(general, "before").await;
    second.wait_delivered(general, "before").await;
    let refused = alice.h().set_age_consent(alice.sid(), general, true).await;
    assert_eq!(refused, Err(ChannelError::Rejected), "not restricted");

    let t = world.server.transport(world.server.port).await;
    let owner = password_sign_in(&t, "owner").await;
    let path = format!("/api/v1/moderation/channels/{general}");
    t.patch_json(&path, &json!({ "nsfw": true }), Some(&owner), None)
        .await
        .unwrap();
    for d in [&mut alice, &mut second] {
        seen(d, "the channel closed", |d| {
            !agreed(d, general) && d.view.channels.iter().any(|c| c.id == general && c.nsfw)
        })
        .await;
        until("the messages gone", || d.ids(general).is_empty()).await;
    }

    alice
        .h()
        .set_age_consent(alice.sid(), general, true)
        .await
        .unwrap();
    for d in [&mut alice, &mut second] {
        seen(d, "consent", |d| agreed(d, general)).await;
        d.wait_delivered(general, "before").await;
    }

    second
        .h()
        .set_age_consent(second.sid(), general, false)
        .await
        .unwrap();
    for d in [&mut alice, &mut second] {
        seen(d, "consent withdrawn", |d| !agreed(d, general)).await;
        until("the messages gone", || d.ids(general).is_empty()).await;
    }
    alice.shutdown().await;
    second.shutdown().await;
}

fn categories(d: &Device) -> Vec<(CategoryId, String)> {
    let list = d.view.categories.iter();
    list.map(|c| (c.id, c.name.to_string())).collect()
}

/// Categories are made, renamed, ordered and removed; only managers get the
/// list, and only they may change it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_manager_changes_the_categories() {
    let world = World::start().await;
    let (mut owner, _) = world.device("owner").await;
    let (mut alice, _) = world.device("alice").await;
    let (h, sid) = (owner.h(), owner.sid());
    let create = |name: &str| ChannelOp::CreateCategory { name: name.into() };
    let refused = alice.h().manage_channels(alice.sid(), create("Mine")).await;
    assert_eq!(refused, Err(ChannelError::Forbidden));

    h.manage_channels(sid, create("One")).await.unwrap();
    h.manage_channels(sid, create("Two")).await.unwrap();
    let taken = h.manage_channels(sid, create("one")).await;
    assert_eq!(taken, Err(ChannelError::NameTaken));
    let has = |d: &Device, name: &str| categories(d).iter().any(|(_, n)| n == name);
    seen(&mut owner, "both", |d| has(d, "One") && has(d, "Two")).await;

    let mut order: Vec<CategoryId> = categories(&owner).iter().map(|c| c.0).collect();
    order.reverse();
    let ask = ChannelOp::OrderCategories {
        order: order.clone(),
    };
    h.manage_channels(sid, ask).await.unwrap();
    seen(&mut owner, "the other order", |d| {
        categories(d).iter().map(|c| c.0).eq(order.iter().copied())
    })
    .await;
    let short = ChannelOp::OrderCategories {
        order: order[1..].to_vec(),
    };
    let stale = h.manage_channels(sid, short).await;
    assert_eq!(stale, Err(ChannelError::Stale));

    let category = order[0];
    let name = "Three".to_owned();
    let rename = ChannelOp::RenameCategory { category, name };
    h.manage_channels(sid, rename).await.unwrap();
    seen(&mut owner, "renamed", |d| has(d, "Three")).await;
    let delete = ChannelOp::DeleteCategory { category };
    h.manage_channels(sid, delete.clone()).await.unwrap();
    seen(&mut owner, "gone", |d| !has(d, "Three")).await;
    let gone = h.manage_channels(sid, delete).await;
    assert_eq!(gone, Err(ChannelError::Gone));
    alice.pump();
    assert!(alice.view.categories.is_empty());
    owner.shutdown().await;
    alice.shutdown().await;
}

/// A channel moves: to another position, into a category and out of it. The
/// manager and everybody else see it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_manager_moves_a_channel() {
    let world = World::start().await;
    let (mut owner, _) = world.device("owner").await;
    let (mut alice, _) = world.device("alice").await;
    let channel = world.seeded.general;
    let (h, sid) = (owner.h(), owner.sid());
    let name = "Moved".to_owned();
    h.manage_channels(sid, ChannelOp::CreateCategory { name })
        .await
        .unwrap();
    let id = |d: &Device| {
        (d.view.categories.iter())
            .find(|c| &*c.name == "Moved")
            .map(|c| c.id)
    };
    seen(&mut owner, "the category", |d| id(d).is_some()).await;
    let category = id(&owner).unwrap();
    let at = |d: &Device| {
        let row = d.view.channels.iter().find(|c| c.id == channel).unwrap();
        (row.category_id, row.position)
    };
    let (before, _) = at(&owner);
    let to = |category, position| ChannelOp::MoveChannels {
        places: vec![ChannelPlace {
            channel,
            position,
            category,
        }],
    };
    let op = to(ChannelCategory::None, 1);
    let refused = alice.h().manage_channels(alice.sid(), op).await;
    assert_eq!(refused, Err(ChannelError::Forbidden));
    let steps = [
        (ChannelCategory::Same, 41, before),
        (ChannelCategory::Is(category), 42, Some(category)),
        (ChannelCategory::None, 43, None),
    ];
    for (to_category, position, want) in steps {
        h.manage_channels(sid, to(to_category, position))
            .await
            .unwrap();
        for d in [&mut owner, &mut alice] {
            seen(d, "the new place", |d| at(d) == (want, position)).await;
        }
    }
    owner.shutdown().await;
    alice.shutdown().await;
}

/// Channels are made in a category and without one, and deleted, by who may;
/// a name can be there once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_manager_makes_and_deletes_a_channel() {
    let world = World::start().await;
    let (mut owner, _) = world.device("owner").await;
    let (mut alice, _) = world.device("alice").await;
    let (h, sid) = (owner.h(), owner.sid());
    let general = |d: &Device| {
        let mut all = d.view.channels.iter();
        all.find(|c| c.id == world.seeded.general).cloned()
    };
    seen(&mut owner, "the channels", |d| general(d).is_some()).await;
    let category = general(&owner).unwrap().category_id;
    let new = |name: &str, kind| NewChannel {
        name: name.to_owned(),
        kind,
        topic: "What for".to_owned(),
        category,
        position: 40,
    };
    let make = |new| ChannelOp::CreateChannel(new);
    let text = new("made-here", ChannelKind::Text);
    let ask = make(text.clone());
    let refused = alice.h().manage_channels(alice.sid(), ask).await;
    assert_eq!(refused, Err(ChannelError::Forbidden));
    let mut voice = new("Made voice", ChannelKind::Voice);
    voice.category = None;
    for new in [&text, &voice] {
        h.manage_channels(sid, make(new.clone())).await.unwrap();
        for d in [&mut owner, &mut alice] {
            seen(d, "the new channel", |d| {
                (d.view.channels.iter()).any(|c| {
                    let place = (c.category_id, c.position);
                    *c.name == *new.name && c.kind == new.kind && place == (new.category, 40)
                })
            })
            .await;
        }
    }
    let again = h.manage_channels(sid, make(text.clone())).await;
    assert_eq!(again, Err(ChannelError::NameTaken));

    let made = |d: &Device| {
        let mut all = d.view.channels.iter();
        all.find(|c| *c.name == *text.name).map(|c| c.id)
    };
    let channel = made(&owner).unwrap();
    let delete = ChannelOp::DeleteChannel { channel };
    let refused = alice.h().manage_channels(alice.sid(), delete.clone()).await;
    assert_eq!(refused, Err(ChannelError::Forbidden));
    h.manage_channels(sid, delete).await.unwrap();
    for d in [&mut owner, &mut alice] {
        seen(d, "the channel gone", |d| made(d).is_none()).await;
    }
    owner.shutdown().await;
    alice.shutdown().await;
}

/// Joining a "Join to create" channel takes the member to a room of their
/// own, which they alone name and limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_member_edits_their_own_voice_room() {
    let world = World::on(Server::start_with_voice().await).await;
    let hub = world.seeded.voice;
    let (mut owner, _) = world.device("owner").await;
    let (mut alice, _) = world.device("alice").await;
    let changes = ChannelChanges {
        join_to_create: Some(true),
        ..ChannelChanges::default()
    };
    let make_hub = ChannelOp::EditChannel {
        channel: hub,
        changes: Box::new(changes),
    };
    let (h, sid) = (owner.h(), owner.sid());
    h.manage_channels(sid, make_hub).await.unwrap();
    seen(&mut alice, "the hub", |d| {
        (d.view.channels.iter()).any(|c| c.id == hub && c.voice.join_to_create)
    })
    .await;
    alice.h().join_voice(alice.sid(), hub).unwrap();

    let room = |d: &Device| {
        let mut all = d.view.channels.iter();
        all.find(|c| c.voice.temporary).cloned()
    };
    for d in [&mut owner, &mut alice] {
        seen(d, "the room", |d| room(d).is_some()).await;
    }
    let made = room(&alice).unwrap();
    assert!(made.voice.owner.is_some() && made.id != hub);
    let edit = ChannelOp::EditRoom {
        channel: made.id,
        name: Some("Quiet corner".to_owned()),
        max_users: Some(4),
    };
    let refused = h.manage_channels(sid, edit.clone()).await;
    assert_eq!(refused, Err(ChannelError::Gone), "somebody else's");
    let answer = alice.h().manage_channels(alice.sid(), edit).await;
    answer.unwrap();
    for d in [&mut owner, &mut alice] {
        seen(d, "the change", |d| {
            room(d).is_some_and(|c| &*c.name == "Quiet corner" && c.voice.max_users == 4)
        })
        .await;
    }
    owner.shutdown().await;
    alice.shutdown().await;
}
