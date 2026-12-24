//! What follows when the viewer's own roles change while they are signed in.

#![allow(
    clippy::unwrap_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

mod common;

use owncord_testserver::FakeServer;
use serde_json::json;

use common::device::Device;
use common::{Harness, ME, TOKEN};

fn has_role(server: &FakeServer, name: &str, ids: &[i64]) {
    let update = json!({"user_id": ME, "role": name, "role_ids": ids});
    server.broadcast("member_update", update);
}

/// The server sends the category list with `ready` and after a change of it,
/// not to a member who is made a manager.
#[tokio::test(start_paused = true)]
async fn who_is_made_a_manager_gets_the_categories_and_loses_them_with_the_role() {
    let server = common::server();
    // `ME` is one of these, without a role of their own.
    server.populate(0, 10);
    server.keep_categories(&["Chat", "Voice"]);
    let mut device = Harness::start(&server, TOKEN, ME);
    device.connected().await;
    let role = |id: i64, permissions: u64| {
        json!({"id": id, "name": "role", "color": null, "permissions": permissions, "position": id,
            "hoist": false})
    };
    server.broadcast(
        "roles_update",
        json!({"roles": [role(2, 0x0002_0000), role(1, 0)]}),
    );
    has_role(&server, "Moderator", &[2, 1]);
    let names = |d: &mut Harness| -> Vec<String> {
        let rows = &d.shown().categories;
        rows.iter().map(|c| c.name.to_string()).collect()
    };
    device
        .until("the categories", |d| names(d) == ["Chat", "Voice"])
        .await;
    has_role(&server, "Member", &[1]);
    device.until("none", |d| names(d).is_empty()).await;
    device.finish().await;
}
