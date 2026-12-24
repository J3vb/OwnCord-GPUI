//! Forum posts end to end against the fake server: a post with tags and a
//! file, one whose answer is lost, the pages of the list, and a post that
//! went while the client was away. The session reaches the fake server in
//! memory under paused tokio time (G-120).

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

use owncord_client::types::{
    ActionOutcome, ForumSort, NewPost, PostOutcome, TagId, ThreadAction, ThreadPage, ThreadQuery,
    ThreadRow, UploadPolicy, WsErrorCode,
};
use owncord_client::uploads::{PostFiles, UploadData, UploadFile};
use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams};
use owncord_core::{ConnectionState, DeltaView, SessionConfig, VisiblePanes};
use owncord_proto::{ChannelId, ClientMessageId, SessionId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use tokio::time::Instant;

const TOKEN: &str = "device-a";
const ME: i64 = 7;
const OTHER: i64 = 2;
const FORUM: i64 = 2;

fn ch(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

fn tag(n: i64) -> TagId {
    TagId::new(n).unwrap()
}

fn post(title: &str, tags: &[i64]) -> NewPost {
    NewPost {
        channel: ch(FORUM),
        title: title.into(),
        content: "Please **add** it.".into(),
        files: Vec::new(),
        tags: tags.iter().map(|t| tag(*t)).collect(),
    }
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

struct Rig {
    server: FakeServer,
    _client: Client,
    h: ClientHandle,
    sid: SessionId,
    view: DeltaView,
}

impl Rig {
    async fn new(server: FakeServer) -> Self {
        server.add_account(TOKEN, ME, "me");
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        let sid = h
            .connect(ConnectParams {
                profile: "fake/a".into(),
                token: SecretString::from(TOKEN),
                connector: Arc::new(MemConnector::new(server.clone())),
                history: server.history(),
                dms: server.dms(),
                channels_source: server.channel_routes(),
                assets: server.assets(),
                uploads: server.uploads(),
                warm: None,
                search: server.search(),
                profile_source: server.profile(),
                privacy_source: server.privacy(),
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
        let rig = Self {
            server,
            _client: client,
            h,
            sid,
            view: DeltaView::default(),
        };
        rig.connected().await;
        rig.h.navigate(VisiblePanes {
            session_id: Some(sid),
            main_channel: Some(ch(FORUM)),
            ..VisiblePanes::default()
        });
        rig
    }

    async fn connected(&self) {
        let st = self.h.connection_state(self.sid).unwrap();
        until("connected", || {
            matches!(*st.borrow(), ConnectionState::Connected { .. })
        })
        .await;
    }

    fn apply(&mut self) -> &DeltaView {
        let groups = self.h.deltas().take_all();
        self.view.apply_all(groups.iter());
        &self.view
    }

    fn known(&mut self, id: ChannelId) -> Option<Arc<ThreadRow>> {
        self.apply().threads.iter().find(|t| t.id == id).cloned()
    }

    async fn create(&self, post: NewPost) -> PostOutcome {
        let mut rx = self.h.create_post(self.sid, post).unwrap();
        rx.recv().await.unwrap()
    }

    async fn page(&self, query: ThreadQuery) -> ThreadPage {
        let rx = self.h.load_threads(self.sid, ch(FORUM), query).unwrap();
        rx.await.unwrap().unwrap()
    }
}

fn forum() -> FakeServer {
    let server = FakeServer::new();
    server.make_forum(FORUM, &["Idea", "Bug"], false);
    server
}

fn ids(page: &ThreadPage) -> Vec<i64> {
    page.threads.iter().map(|t| t.id.get()).collect()
}

/// A post carries its tags and its file; the session knows it before the
/// writer hears of it, and its tags change afterwards.
#[tokio::test(start_paused = true)]
async fn a_post_goes_out_with_its_tags_and_file() {
    let mut r = Rig::new(forum()).await;
    let row = (r.apply().channels.iter())
        .find(|c| c.id == ch(FORUM))
        .cloned()
        .unwrap();
    let board = row.forum.as_ref().unwrap();
    assert_eq!(&*board.tag(tag(2)).unwrap().name, "Bug");

    let up = r.h.uploads();
    let policy = UploadPolicy {
        max_upload_bytes: 1000,
        blocked_extensions: Vec::new(),
        allowed_extensions: Vec::new(),
        thumbnails: false,
        staged_lifetime_seconds: Some(3600),
    };
    let file = UploadFile {
        name: "a.png".into(),
        data: UploadData::Bytes(Arc::from(&b"0123"[..])),
    };
    up.add(r.sid, ch(FORUM), file, &policy, Some(true)).unwrap();
    assert_eq!(up.post_files(r.sid, ch(FORUM), false), PostFiles::Uploading);
    until("uploaded", || {
        up.post_files(r.sid, ch(FORUM), false) != PostFiles::Uploading
    })
    .await;
    let PostFiles::Ready(files) = up.post_files(r.sid, ch(FORUM), false) else {
        panic!("not uploaded");
    };
    let mut new = post("Dark mode", &[1]);
    new.files = files;
    let PostOutcome::Created { post, skipped } = r.create(new).await else {
        panic!("not created");
    };
    up.end_post(r.sid, ch(FORUM), true, &skipped);
    let id = post.unwrap();
    let t = r.known(id).unwrap();
    assert_eq!((&*t.name, t.replies()), ("Dark mode", 0));
    assert_eq!(t.following, Some(true));
    let p = t.post.as_ref().unwrap();
    assert_eq!(&*p.tags, [tag(1)]);
    let opening = p.opening.as_ref().unwrap();
    assert_eq!(opening.preview.text(), "Please add it.");
    assert!(opening.has_files);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(r.server.withdrawn_uploads().is_empty());

    let tags = ThreadAction::Update {
        thread: id,
        name: None,
        archived: None,
        locked: None,
        auto_archive_minutes: None,
        tags: Some(vec![tag(2)]),
    };
    let done = r.h.thread_action(r.sid, tags).unwrap().await.unwrap();
    assert_eq!(done, ActionOutcome::Done);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let t = r.known(id).unwrap();
    assert_eq!(&*t.post.as_ref().unwrap().tags, [tag(2)]);
}

/// Edge case: the socket drops after the server stored the post and before
/// it said so. Sending it again answers with that post, and there is one.
#[tokio::test(start_paused = true)]
async fn a_lost_answer_makes_no_second_post() {
    let r = Rig::new(forum()).await;
    r.server.script(|s| s.cut_before_ack = true);
    assert_eq!(
        r.create(post("Dark mode", &[])).await,
        PostOutcome::Unconfirmed
    );
    assert_eq!(
        r.create(post("Dark mode", &[])).await,
        PostOutcome::NotSent,
        "offline"
    );
    r.connected().await;
    let again = r.create(post("Dark mode", &[])).await;
    assert!(matches!(again, PostOutcome::Created { post: Some(_), .. }));
    assert_eq!(r.server.post_titles(FORUM), ["Dark mode"]);
    // The same words in a new post are a new post.
    let twice = r.create(post("Dark mode", &[])).await;
    assert!(matches!(twice, PostOutcome::Created { .. }));
    assert_eq!(r.server.post_titles(FORUM).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_refused_and_an_unanswered_post_say_so() {
    let server = forum();
    server.make_forum(FORUM, &["Idea"], true);
    let r = Rig::new(server).await;
    let refused = PostOutcome::Refused {
        code: Some(WsErrorCode::BadRequest),
        retry_after: None,
    };
    assert_eq!(r.create(post("No tag", &[])).await, refused);
    assert_eq!(r.create(post(" ", &[1])).await, PostOutcome::NotSent);
    r.server.script(|s| s.swallow_sends = true);
    let start = Instant::now();
    assert_eq!(r.create(post("Lost", &[1])).await, PostOutcome::Unconfirmed);
    assert_eq!(start.elapsed().as_secs(), 20);
}

/// The list pages in either order and by tag.
#[tokio::test(start_paused = true)]
async fn the_list_pages_by_order_and_tag() {
    let server = forum();
    let a = server.add_post(FORUM, OTHER, "a", &[1], "2026-12-20 12:00:00");
    let b = server.add_post(FORUM, OTHER, "b", &[2], "2026-12-20 11:00:00");
    let c = server.add_post(FORUM, OTHER, "c", &[1], "2026-12-20 10:00:00");
    let r = Rig::new(server).await;
    let first = ThreadQuery {
        limit: Some(2),
        ..ThreadQuery::default()
    };
    let page = r.page(first.clone()).await;
    assert_eq!((ids(&page), page.has_more), (vec![a, b], true));
    let next = ThreadQuery {
        before: Some(page.next_before),
        ..first
    };
    assert_eq!(ids(&r.page(next).await), [c]);
    let newest = ThreadQuery {
        sort: ForumSort::Created,
        tags: vec![tag(1)],
        ..ThreadQuery::default()
    };
    assert_eq!(ids(&r.page(newest).await), [c, a]);
}

/// Edge case: a post is deleted while nothing listens. The next first page
/// takes it away; a post further down than that page stays.
#[tokio::test(start_paused = true)]
async fn a_post_deleted_while_away_goes_with_the_next_first_page() {
    let server = forum();
    let gone = server.add_post(FORUM, OTHER, "gone", &[], "2026-12-20 12:00:00");
    let top = server.add_post(FORUM, OTHER, "top", &[], "2026-12-20 11:00:00");
    let low = server.add_post(FORUM, OTHER, "low", &[], "2026-12-20 09:00:00");
    let mut r = Rig::new(server).await;
    r.page(ThreadQuery::default()).await;
    assert!(r.known(ch(gone)).is_some() && r.known(ch(low)).is_some());
    r.server.drop_post(gone);
    let one = ThreadQuery {
        limit: Some(1),
        ..ThreadQuery::default()
    };
    let page = r.page(one.clone()).await;
    assert_eq!(ids(&page), [top]);
    assert!(r.known(ch(gone)).is_none());
    assert!(r.known(ch(low)).is_some());

    // One further down goes with the page it should be on.
    let last = r
        .server
        .add_post(FORUM, OTHER, "last", &[], "2026-12-20 08:00:00");
    r.page(ThreadQuery::default()).await;
    r.server.drop_post(low);
    let page = r.page(one.clone()).await;
    let next = ThreadQuery {
        before: Some(page.next_before),
        ..one
    };
    assert_eq!(ids(&r.page(next).await), [last]);
    assert!(r.known(ch(low)).is_none());
}

/// A post was archived, or deleted, while nothing listened and it was open:
/// it is not taken for deleted because the list has it no more, but read.
#[tokio::test(start_paused = true)]
async fn an_open_post_missing_from_the_list_is_read() {
    let server = forum();
    let p = server.add_post(FORUM, OTHER, "p", &[], "2026-12-20 12:00:00");
    server.add_post(FORUM, OTHER, "q", &[], "2026-12-20 11:00:00");
    let mut r = Rig::new(server).await;
    r.page(ThreadQuery::default()).await;
    let panes = VisiblePanes {
        session_id: Some(r.sid),
        main_channel: Some(ch(FORUM)),
        thread: Some(ch(p)),
        ..VisiblePanes::default()
    };
    r.h.navigate(panes);
    tokio::time::sleep(Duration::from_secs(5)).await;
    r.server.archive_quietly(p);
    r.page(ThreadQuery::default()).await;
    until("the post is read", || {
        r.known(ch(p)).is_some_and(|t| t.archived)
    })
    .await;
    r.server.drop_post(p);
    r.page(ThreadQuery {
        archived: true,
        ..ThreadQuery::default()
    })
    .await;
    until("the post is gone", || r.known(ch(p)).is_none()).await;
}

/// `ready` names a followed post without its tags: opening it reads them.
#[tokio::test(start_paused = true)]
async fn a_followed_post_gets_its_tags_when_it_opens() {
    let server = forum();
    let p = server.add_post(FORUM, ME, "p", &[1], "2026-12-20 12:00:00");
    server.follow_quietly(ME, p);
    let mut r = Rig::new(server).await;
    let row = r.known(ch(p)).expect("in ready");
    assert!(row.post.is_none());
    r.h.navigate(VisiblePanes {
        session_id: Some(r.sid),
        main_channel: Some(ch(FORUM)),
        thread: Some(ch(p)),
        ..VisiblePanes::default()
    });
    until("its tags", || {
        r.known(ch(p)).is_some_and(|t| t.post.is_some())
    })
    .await;
}

/// After a restore the server takes no id made before its retry floor, which
/// may lie ahead of its clock.
#[tokio::test(start_paused = true)]
async fn a_post_is_sent_under_an_id_past_the_retry_floor() {
    let server = forum();
    let floor = 1_800_000_300_000_u64;
    server.script(|s| {
        s.ready_patches
            .push_back(serde_json::json!({ "capabilities": {
                "message_retry_window_seconds": 86400, "message_retry_floor_ms": floor,
                "forums": true, "game_activity": true, "link_previews": true,
                "listening_activity": true, "sidebar_pins": true, "threads": true,
                "thread_follows": true
            }}));
    });
    let r = Rig::new(server).await;
    r.create(post("Dark mode", &[])).await;
    let frames = r.server.client_frames("forum_post_create");
    let id = frames[0]["payload"]["client_message_id"].as_str().unwrap();
    let id: ClientMessageId = serde_json::from_value(serde_json::json!(id)).unwrap();
    assert!(id.millis() >= floor);
}
