//! Group DMs through the client against the fake server: create, rename,
//! add, remove, transfer, leave and the icon, each as a member sees it.
//! Every user is a client of their own on one fake server, under paused
//! tokio time (G-120).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::sync::Arc;
use std::time::Duration;

use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams, DmError};
use owncord_core::{
    ConnectionState, DeltaView, DmRow, MessageRow, SessionConfig, VisiblePanes, WindowKey,
};
use owncord_proto::payloads::MessageKind;
use owncord_proto::{ChannelId, ChatMessageKind, SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use tokio::time::Instant;

fn uid(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

fn cid(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

/// One signed-in user: a client, its session and the view of its deltas.
struct User {
    _client: Client,
    h: ClientHandle,
    sid: SessionId,
    view: DeltaView,
}

impl User {
    async fn join(server: &FakeServer, id: i64) -> Self {
        let token = format!("device-{id}");
        server.add_account(&token, id, &format!("user{id}"));
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        let sid = h
            .connect(ConnectParams {
                profile: format!("fake/{token}"),
                token: SecretString::from(token),
                connector: Arc::new(MemConnector::new(server.clone())),
                history: server.history_for(id),
                dms: server.dms_for(id),
                assets: server.assets(),
                warm: None,
                search: server.search(),
                profile_source: server.profile(),
                privacy_source: server.privacy(),
                channels_source: server.channel_routes(),
                uploads: server.uploads(),
                config: SessionConfig::default(),
                clock: Arc::new(ManualClock::new(1_800_000_000_000)),
                identity_public_key: None,
                first_sign_in: false,
                leave_owed: false,
                account: None,
                server: None,
                media: None,
            })
            .await
            .unwrap();
        let st = h.connection_state(sid).unwrap();
        until("connected", || {
            matches!(*st.borrow(), ConnectionState::Connected { .. })
        })
        .await;
        Self {
            _client: client,
            h,
            sid,
            view: DeltaView::default(),
        }
    }

    fn pump(&mut self) {
        let groups = self.h.deltas().take_all();
        self.view.apply_all(groups.iter());
    }

    async fn until(&mut self, what: &str, f: impl Fn(&DeltaView) -> bool) {
        let end = Instant::now() + Duration::from_secs(120);
        loop {
            self.pump();
            if f(&self.view) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn dm(&mut self, channel: ChannelId) -> Option<Arc<DmRow>> {
        self.pump();
        self.view.dms.iter().find(|r| r.id == channel).cloned()
    }

    fn dm_ids(&mut self) -> Vec<i64> {
        self.pump();
        self.view.dms.iter().map(|r| r.id.get()).collect()
    }

    /// Shows `channel` in the main pane, so its rows load and stay live.
    fn show(&self, channel: ChannelId) {
        self.h.navigate(VisiblePanes {
            session_id: Some(self.sid),
            main_channel: Some(channel),
            window_focused: true,
            main_at_bottom: true,
            ..VisiblePanes::default()
        });
    }

    fn rows(&mut self, channel: ChannelId) -> Vec<Arc<MessageRow>> {
        self.pump();
        self.view
            .windows
            .get(&WindowKey(channel))
            .cloned()
            .unwrap_or_default()
    }

    /// The `group_*` rows of `channel`, oldest first.
    fn group_rows(&mut self, channel: ChannelId) -> Vec<Arc<MessageRow>> {
        self.rows(channel)
            .into_iter()
            .filter(|r| r.group_event.is_some())
            .collect()
    }
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn kind(r: &MessageRow) -> Option<ChatMessageKind> {
    match r.kind {
        Some(MessageKind::Known(k)) => Some(k),
        _ => None,
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(200)).await;
}

/// A group of the owner 7 with 8 and 9, named "Lunch crew".
fn lunch(server: &FakeServer) -> i64 {
    server.add_group(7, &[7, 8, 9], "Lunch crew")
}

#[tokio::test(start_paused = true)]
async fn creating_a_group_lists_it_with_its_owner_for_every_member() {
    let server = FakeServer::new();
    let mut a = User::join(&server, 7).await;
    let mut b = User::join(&server, 8).await;

    let channel =
        a.h.create_group_dm(a.sid, vec![uid(8), uid(9)], "Lunch crew".into())
            .await
            .unwrap();
    // The reply upserts it: the creator has it as soon as the call answers.
    let row = a.dm(channel).expect("creator lists the new group");
    assert!(row.is_group);
    assert_eq!(row.owner, Some(uid(7)));
    assert_eq!(&*row.name, "Lunch crew");
    let peers: Vec<i64> = row.peers.iter().map(|p| p.id.get()).collect();
    assert_eq!(peers, vec![8, 9]);

    // A member hears of it from their own `dm_channel_open`, from their seat.
    b.until("member lists the group", |v| {
        v.dms.iter().any(|r| r.id == channel)
    })
    .await;
    let theirs = b.dm(channel).unwrap();
    assert!(theirs.is_group);
    assert_eq!(theirs.owner, Some(uid(7)));
    let peers: Vec<i64> = theirs.peers.iter().map(|p| p.id.get()).collect();
    assert_eq!(peers, vec![7, 9]);
}

#[tokio::test(start_paused = true)]
async fn a_group_needs_two_to_nine_others() {
    let server = FakeServer::new();
    let a = User::join(&server, 7).await;
    let one =
        a.h.create_group_dm(a.sid, vec![uid(8)], String::new())
            .await;
    assert_eq!(one, Err(DmError::Rejected));
    // Naming yourself does not count.
    let me =
        a.h.create_group_dm(a.sid, vec![uid(7), uid(8)], String::new())
            .await;
    assert_eq!(me, Err(DmError::Rejected));
    let ten: Vec<UserId> = (20..30).map(uid).collect();
    let many = a.h.create_group_dm(a.sid, ten, String::new()).await;
    assert_eq!(many, Err(DmError::Rejected));
}

#[tokio::test(start_paused = true)]
async fn renaming_shows_the_new_name_and_a_group_rename_row() {
    let server = FakeServer::new();
    let channel = cid(lunch(&server));
    let mut a = User::join(&server, 7).await;
    let mut b = User::join(&server, 8).await;
    a.show(channel);

    // Any member may rename, not only the owner.
    b.h.rename_group_dm(b.sid, channel, "Raid night".into())
        .await
        .unwrap();
    assert_eq!(&*b.dm(channel).unwrap().name, "Raid night");
    a.until("owner sees the new name", |v| {
        v.dms
            .iter()
            .any(|r| r.id == channel && &*r.name == "Raid night")
    })
    .await;
    a.until("rename row", |v| {
        v.windows
            .get(&WindowKey(channel))
            .is_some_and(|w| w.iter().any(|r| r.group_event.is_some()))
    })
    .await;
    let rows = a.group_rows(channel);
    assert_eq!(rows.len(), 1);
    assert_eq!(kind(&rows[0]), Some(ChatMessageKind::GroupRename));
    assert_eq!(rows[0].author, uid(8));
    assert_eq!(
        rows[0].group_event.as_ref().unwrap().name.as_deref(),
        Some("Raid night")
    );

    // The same name again writes no row and sends nothing.
    b.h.rename_group_dm(b.sid, channel, "Raid night".into())
        .await
        .unwrap();
    settle().await;
    assert_eq!(a.group_rows(channel).len(), 1);

    // An empty name clears it; the row says so with `""`.
    b.h.rename_group_dm(b.sid, channel, String::new())
        .await
        .unwrap();
    a.until("cleared name row", |v| {
        v.windows
            .get(&WindowKey(channel))
            .is_some_and(|w| w.iter().filter(|r| r.group_event.is_some()).count() == 2)
    })
    .await;
    let rows = a.group_rows(channel);
    assert_eq!(
        rows[1].group_event.as_ref().unwrap().name.as_deref(),
        Some("")
    );
    assert_eq!(&*a.dm(channel).unwrap().name, "");
}

#[tokio::test(start_paused = true)]
async fn adding_members_writes_a_row_each_and_a_full_group_refuses() {
    let server = FakeServer::new();
    let channel = cid(lunch(&server));
    let mut a = User::join(&server, 7).await;
    let mut d = User::join(&server, 10).await;
    a.show(channel);

    a.h.add_group_members(a.sid, channel, vec![uid(10), uid(11)])
        .await
        .unwrap();
    assert_eq!(a.dm(channel).unwrap().peers.len(), 4);
    // The added user hears of the DM, then of the rows, in that order.
    d.until("added user lists the group", |v| {
        v.dms.iter().any(|r| r.id == channel)
    })
    .await;
    a.until("two add rows", |v| {
        v.windows
            .get(&WindowKey(channel))
            .is_some_and(|w| w.iter().filter(|r| r.group_event.is_some()).count() == 2)
    })
    .await;
    let targets: Vec<Option<UserId>> = a
        .group_rows(channel)
        .iter()
        .map(|r| {
            assert_eq!(kind(r), Some(ChatMessageKind::GroupAdd));
            r.group_event.as_ref().unwrap().target_user_id
        })
        .collect();
    assert_eq!(targets, vec![Some(uid(10)), Some(uid(11))]);

    // 5 members now; 5 more fit, a sixth does not.
    a.h.add_group_members(a.sid, channel, (20..25).map(uid).collect())
        .await
        .unwrap();
    assert_eq!(server.group_members(channel.get()).unwrap().len(), 10);
    let over = a.h.add_group_members(a.sid, channel, vec![uid(30)]).await;
    assert_eq!(over, Err(DmError::Full));
    // Nobody was added by the refusal.
    assert_eq!(server.group_members(channel.get()).unwrap().len(), 10);
    // Adding only people already in is a malformed request.
    let again = a.h.add_group_members(a.sid, channel, vec![uid(8)]).await;
    assert_eq!(again, Err(DmError::Rejected));
}

#[tokio::test(start_paused = true)]
async fn an_owner_removes_a_member_who_loses_the_dm_while_others_get_a_row() {
    let server = FakeServer::new();
    let channel = cid(lunch(&server));
    let mut a = User::join(&server, 7).await;
    let mut b = User::join(&server, 8).await;
    let mut c = User::join(&server, 9).await;
    a.until("owner lists it", |v| v.dms.len() == 1).await;
    b.until("member lists it", |v| v.dms.len() == 1).await;
    c.show(channel);

    a.h.remove_group_member(a.sid, channel, uid(8))
        .await
        .unwrap();
    b.until("removed member loses the DM", |v| v.dms.is_empty())
        .await;
    assert!(b.dm_ids().is_empty());
    c.until("remove row", |v| {
        v.windows
            .get(&WindowKey(channel))
            .is_some_and(|w| w.iter().any(|r| r.group_event.is_some()))
    })
    .await;
    let rows = c.group_rows(channel);
    assert_eq!(kind(&rows[0]), Some(ChatMessageKind::GroupRemove));
    assert_eq!(rows[0].author, uid(7));
    assert_eq!(
        rows[0].group_event.as_ref().unwrap().target_user_id,
        Some(uid(8))
    );
    // The rest see the new membership; the removed member got no row.
    c.until("peers refreshed", |v| {
        v.dms.iter().any(|r| r.id == channel && r.peers.len() == 1)
    })
    .await;
    settle().await;
    assert!(b.dm_ids().is_empty());
    assert_eq!(server.group_members(channel.get()).unwrap(), vec![7, 9]);
}

#[tokio::test(start_paused = true)]
async fn only_the_owner_removes_or_transfers() {
    let server = FakeServer::new();
    let channel = cid(lunch(&server));
    let b = User::join(&server, 8).await;
    let removed = b.h.remove_group_member(b.sid, channel, uid(9)).await;
    assert_eq!(removed, Err(DmError::Refused));
    let handed = b.h.transfer_group_owner(b.sid, channel, uid(9)).await;
    assert_eq!(handed, Err(DmError::Refused));
    assert_eq!(server.group_owner(channel.get()), Some(7));
    // Someone outside the group does not find it.
    let outsider = User::join(&server, 12).await;
    let gone = outsider
        .h
        .rename_group_dm(outsider.sid, channel, "x".into())
        .await;
    assert_eq!(gone, Err(DmError::NotFound));
}

#[tokio::test(start_paused = true)]
async fn the_owner_leaving_passes_ownership_to_the_lowest_id() {
    let server = FakeServer::new();
    // Join order is not id order: 9 joined before 8.
    let channel = cid(server.add_group(7, &[7, 9, 8], "Lunch crew"));
    let mut a = User::join(&server, 7).await;
    let mut b = User::join(&server, 8).await;
    let mut c = User::join(&server, 9).await;
    b.show(channel);
    a.until("owner lists it", |v| v.dms.len() == 1).await;
    c.until("member lists it", |v| v.dms.len() == 1).await;

    a.h.close_dm(a.sid, channel).await.unwrap();
    a.until("leaver loses the DM", |v| v.dms.is_empty()).await;
    // The refreshed summary names the new owner, and a leave row follows.
    b.until("new owner shown", |v| {
        v.dms
            .iter()
            .any(|r| r.id == channel && r.owner == Some(uid(8)))
    })
    .await;
    c.until("new owner shown to the other member", |v| {
        v.dms
            .iter()
            .any(|r| r.id == channel && r.owner == Some(uid(8)))
    })
    .await;
    b.until("leave row", |v| {
        v.windows
            .get(&WindowKey(channel))
            .is_some_and(|w| w.iter().any(|r| r.group_event.is_some()))
    })
    .await;
    let rows = b.group_rows(channel);
    assert_eq!(kind(&rows[0]), Some(ChatMessageKind::GroupLeave));
    assert_eq!(rows[0].author, uid(7));
    assert_eq!(server.group_owner(channel.get()), Some(8));

    // The new owner can now act as owner.
    b.h.remove_group_member(b.sid, channel, uid(9))
        .await
        .unwrap();
    c.until("removed member loses the DM", |v| v.dms.is_empty())
        .await;
}

#[tokio::test(start_paused = true)]
async fn transferring_the_group_sends_opens_only_and_removing_an_icon_writes_a_row() {
    let server = FakeServer::new();
    let channel = cid(lunch(&server));
    server.set_group_icon(channel.get(), "/api/v1/files/icon");
    let mut a = User::join(&server, 7).await;
    let mut b = User::join(&server, 8).await;
    a.show(channel);
    a.until("listed", |v| {
        v.dms.iter().any(|r| &*r.icon == "/api/v1/files/icon")
    })
    .await;

    a.h.transfer_group_owner(a.sid, channel, uid(8))
        .await
        .unwrap();
    b.until("new owner sees it", |v| {
        v.dms
            .iter()
            .any(|r| r.id == channel && r.owner == Some(uid(8)))
    })
    .await;
    settle().await;
    assert!(a.group_rows(channel).is_empty(), "a transfer writes no row");
    assert_eq!(a.dm(channel).unwrap().owner, Some(uid(8)));

    // Any member removes the icon.
    b.h.remove_group_icon(b.sid, channel).await.unwrap();
    assert_eq!(&*b.dm(channel).unwrap().icon, "");
    a.until("icon row", |v| {
        v.windows
            .get(&WindowKey(channel))
            .is_some_and(|w| w.iter().any(|r| r.group_event.is_some()))
    })
    .await;
    let rows = a.group_rows(channel);
    assert_eq!(kind(&rows[0]), Some(ChatMessageKind::GroupIcon));
    assert_eq!(
        rows[0].group_event.as_ref().unwrap().icon_removed,
        Some(true)
    );
    // No icon left: the same call changes nothing and writes no row.
    b.h.remove_group_icon(b.sid, channel).await.unwrap();
    settle().await;
    assert_eq!(a.group_rows(channel).len(), 1);
}

/// Edge case (a): a route that answers `204 No Content` after the change
/// committed still succeeds, and the list catches up from the
/// `dm_channel_open` frame instead of the missing body.
#[tokio::test(start_paused = true)]
async fn a_204_answer_still_succeeds_and_the_list_catches_up_from_the_frame() {
    let server = FakeServer::new();
    let channel = cid(lunch(&server));
    let mut a = User::join(&server, 7).await;
    a.until("listed", |v| v.dms.len() == 1).await;

    server.answer_group_routes_without_body(1);
    a.h.rename_group_dm(a.sid, channel, "Raid night".into())
        .await
        .expect("a missing body is not a failure");
    a.until("the frame brings the name", |v| {
        v.dms
            .iter()
            .any(|r| r.id == channel && &*r.name == "Raid night")
    })
    .await;
    assert_eq!(
        server.group_name(channel.get()).as_deref(),
        Some("Raid night")
    );

    // The same for the other routes that may answer without a body.
    server.answer_group_routes_without_body(2);
    a.h.add_group_members(a.sid, channel, vec![uid(10)])
        .await
        .unwrap();
    a.h.transfer_group_owner(a.sid, channel, uid(8))
        .await
        .unwrap();
    a.until("owner from the frame", |v| {
        v.dms
            .iter()
            .any(|r| r.id == channel && r.owner == Some(uid(8)) && r.peers.len() == 3)
    })
    .await;
}

/// Edge case (b): the viewer is removed while a group route of theirs is in
/// flight. The reply arrives after `dm_channel_close`; the group must not
/// come back in their list.
#[tokio::test(start_paused = true)]
async fn a_member_removed_while_their_route_is_in_flight_never_sees_the_group_again() {
    let server = FakeServer::new();
    let channel = cid(lunch(&server));
    let a = User::join(&server, 7).await;
    let mut b = User::join(&server, 8).await;
    b.until("member lists it", |v| v.dms.len() == 1).await;

    // The member renames to the name it already has: the server commits
    // nothing and sends no frame, but the answer is held on its way.
    server.hold_group_replies();
    let hb = b.h.clone();
    let sid = b.sid;
    let rename =
        tokio::spawn(async move { hb.rename_group_dm(sid, channel, "Lunch crew".into()).await });
    until("the route reached the server", || {
        server.group_replies_waiting() == 1
    })
    .await;

    // Meanwhile the owner removes the member: the close reaches them first.
    a.h.remove_group_member(a.sid, channel, uid(8))
        .await
        .unwrap();
    b.until("closed", |v| v.dms.is_empty()).await;

    // The held answer (still the group, as it was) now arrives.
    server.release_group_replies();
    assert_eq!(rename.await.unwrap(), Ok(()));
    settle().await;
    assert!(b.dm_ids().is_empty(), "the reply brought the group back");
    assert_eq!(server.group_members(channel.get()).unwrap(), vec![7, 9]);
}
