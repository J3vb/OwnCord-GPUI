//! Forwarding against the real server: a copy sent twice with one id, the
//! text that follows it, and a place that is not there, as another person
//! sees it.

use owncord_client::types::{ActionOutcome, ForwardAction};
use owncord_proto::{ChannelId, ClientMessageId, WsErrorCode};

use crate::harness::{Device, Server, password_sign_in, until};

async fn act(device: &Device, action: ForwardAction) -> ActionOutcome {
    let rx = device.h().forward(device.sid(), action).unwrap();
    rx.await.unwrap()
}

async fn new_id(device: &Device) -> ClientMessageId {
    let id = device.h().new_message_id(device.sid()).unwrap();
    id.await.unwrap().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn forwards() {
    let server = Server::start().await;
    let general = server.seed().await.general;
    let mut people = Vec::new();
    for name in ["alice", "bob"] {
        let t = server.transport(server.port).await;
        let token = password_sign_in(&t, name).await;
        let mut device = Device::new(name);
        device.connect(t, token, general).await;
        device.wait_connected().await;
        people.push(device);
    }
    let (mut bob, mut alice) = (people.pop().unwrap(), people.pop().unwrap());

    alice.send(general, "the plan").await;
    alice.wait_delivered(general, "the plan").await;
    let message = alice.with_content(general, "the plan")[0]
        .server_id()
        .unwrap();

    let copy = |to, id| ForwardAction::Copy { message, to, id };
    let action = copy(general, new_id(&bob).await);
    assert_eq!(act(&bob, action.clone()).await, ActionOutcome::Done);
    assert_eq!(
        act(&bob, action).await,
        ActionOutcome::Done,
        "a retry is answered"
    );
    let note = ForwardAction::Note {
        to: general,
        id: new_id(&bob).await,
        text: "read this".into(),
    };
    assert_eq!(act(&bob, note).await, ActionOutcome::Done);

    for device in [&mut alice, &mut bob] {
        until("the text is there", || {
            !device.with_content(general, "read this").is_empty()
        })
        .await;
        let rows = device.with_content(general, "the plan");
        assert_eq!(rows.len(), 2, "one message and one copy");
        assert!(rows[0].forward.is_none());
        let from = rows[1].forward.as_deref().unwrap();
        assert_eq!(from.source_channel_id, general);
        assert_eq!(from.source_message_id, Some(message));
    }

    let nowhere = ChannelId::new(999_999).unwrap();
    let action = copy(nowhere, new_id(&bob).await);
    let refused = act(&bob, action).await;
    assert!(
        matches!(
            refused,
            ActionOutcome::Refused(Some(WsErrorCode::NotFound | WsErrorCode::Forbidden))
        ),
        "{refused:?}"
    );
    for device in [alice, bob] {
        device.assert_protocol_clean();
        device.shutdown().await;
    }
}
