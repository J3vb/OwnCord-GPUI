//! The channel routes: the viewer's consent for an age-restricted channel.

use owncord_client::ChannelError;
use owncord_proto::ChannelId;
use serde_json::json;

use super::actions::{World, seen};
use crate::harness::{Device, password_sign_in, until};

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
