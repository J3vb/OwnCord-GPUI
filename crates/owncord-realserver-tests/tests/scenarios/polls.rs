//! Polls against the real server: post one twice with one id, vote, change
//! and remove the vote, and end it, as two people see it.

use owncord_client::types::{ActionOutcome, PollAction, PollDraft, PollRow};
use owncord_proto::{ChannelId, WsErrorCode};

use crate::harness::{Device, Server, password_sign_in, until};

/// The counts, the viewer's own answers and whether it ended.
type Shown = (Vec<u64>, Vec<i64>, bool);

fn shown(device: &mut Device, channel: ChannelId) -> Vec<Shown> {
    let shown = |p: &PollRow| {
        (
            p.answers.iter().map(|a| a.count).collect(),
            p.answers.iter().filter(|a| a.mine).map(|a| a.id).collect(),
            p.ended,
        )
    };
    let rows = device.rows(channel);
    rows.iter()
        .filter_map(|r| r.poll.as_deref())
        .map(shown)
        .collect()
}

async fn act(device: &Device, action: PollAction) -> ActionOutcome {
    let rx = device.h().poll_action(device.sid(), action).unwrap();
    rx.await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn polls() {
    let server = Server::start().await;
    let seeded = server.seed().await;
    let general = seeded.general;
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

    let id = alice.h().new_message_id(alice.sid()).unwrap();
    let id = id.await.unwrap().unwrap();
    let draft = PollDraft {
        question: " Lunch? ".into(),
        answers: vec![
            ("Pizza".into(), "🍕".into()),
            (String::new(), String::new()),
            ("Sushi".into(), String::new()),
        ],
        hours: 24,
        multi: false,
    };
    let create = PollAction::Create {
        channel: general,
        id,
        draft,
    };
    assert_eq!(act(&alice, create.clone()).await, ActionOutcome::Done);
    assert_eq!(
        act(&alice, create).await,
        ActionOutcome::Done,
        "a retry is answered"
    );
    let blank: Shown = (vec![0, 0], vec![], false);
    until("the poll is there", || {
        shown(&mut bob, general) == std::slice::from_ref(&blank)
            && shown(&mut alice, general) == std::slice::from_ref(&blank)
    })
    .await;
    let row = bob.rows(general).into_iter().find(|r| r.poll.is_some());
    let row = row.unwrap();
    let poll = row.poll.as_deref().unwrap();
    assert_eq!(&*poll.question, "Lunch?");
    assert_eq!(poll.answers[0].emoji.as_deref(), Some("🍕"));
    assert!(poll.expires_at_ms.is_some());
    let message = row.server_id().unwrap();

    let vote = |answers: &[i64]| PollAction::Vote {
        message,
        answers: answers.to_vec(),
    };
    assert_eq!(act(&bob, vote(&[2])).await, ActionOutcome::Done);
    assert_eq!(act(&alice, vote(&[2])).await, ActionOutcome::Done);
    until("both votes are counted", || {
        shown(&mut bob, general) == [(vec![0, 2], vec![2], false)]
            && shown(&mut alice, general) == [(vec![0, 2], vec![2], false)]
    })
    .await;
    assert_eq!(
        act(&bob, vote(&[1, 2])).await,
        ActionOutcome::Refused(Some(WsErrorCode::BadRequest)),
        "one answer only"
    );
    assert_eq!(act(&bob, vote(&[])).await, ActionOutcome::Done);
    until("bob's vote is gone", || {
        shown(&mut bob, general) == [(vec![0, 1], vec![], false)]
            && shown(&mut alice, general) == [(vec![0, 1], vec![2], false)]
    })
    .await;

    assert_eq!(
        act(&bob, PollAction::End { message }).await,
        ActionOutcome::Refused(Some(WsErrorCode::Forbidden))
    );
    assert_eq!(
        act(&alice, PollAction::End { message }).await,
        ActionOutcome::Done
    );
    until("it ended", || {
        shown(&mut bob, general) == [(vec![0, 1], vec![], true)]
            && shown(&mut alice, general) == [(vec![0, 1], vec![2], true)]
    })
    .await;
    assert_eq!(
        act(&bob, vote(&[1])).await,
        ActionOutcome::Refused(Some(WsErrorCode::PollEnded))
    );
    alice.assert_protocol_clean();
    bob.assert_protocol_clean();
    alice.shutdown().await;
    bob.shutdown().await;
}
