//! A forum on the real server: a post with a tag and a file, the pages of
//! the list, a post whose tags change, and the forum's settings.

use std::sync::Arc;

use owncord_client::forums::{ForumSettings, ForumSettingsError, ForumTagWrite};
use owncord_client::types::{
    ForumSort, NewPost, PostOutcome, TagId, ThreadAction, ThreadPage, ThreadQuery, WsErrorCode,
};
use owncord_client::uploads::{PostFiles, UploadData, UploadFile};
use owncord_core::VisiblePanes;
use owncord_proto::ChannelId;
use serde_json::{Value, json};

use crate::actions::{World, done, seen};
use crate::harness::{Device, password_sign_in, post, until};

/// Makes a forum with the tags "Idea" and "Bug"; a post must have one.
async fn forum(world: &World) -> ChannelId {
    let t = world.server.transport(world.server.port).await;
    let owner = password_sign_in(&t, "owner").await;
    let made = json!({ "name": "ideas", "type": "forum" });
    let made = post(&t, "/admin/api/channels", &made, Some(&owner)).await;
    let id = made["id"].as_i64().unwrap();
    let settings = json!({
        "tags": [{ "name": "Idea", "emoji": "💡" }, { "name": "Bug", "emoji": "" }],
        "require_tag": true,
        "default_auto_archive_minutes": 1440,
    });
    let path = format!("/admin/api/channels/{id}/forum");
    let reply = t.put_json(&path, &settings, Some(&owner), None).await;
    let _: Value = serde_json::from_slice(&reply.unwrap()).unwrap();
    ChannelId::new(id).unwrap()
}

async fn create(device: &Device, post: NewPost) -> PostOutcome {
    let mut rx = device.h().create_post(device.sid(), post).unwrap();
    rx.recv().await.unwrap()
}

async fn page(device: &Device, forum: ChannelId, query: ThreadQuery) -> ThreadPage {
    let rx = device.h().load_threads(device.sid(), forum, query);
    rx.unwrap().await.unwrap().unwrap()
}

fn ids(page: &ThreadPage) -> Vec<ChannelId> {
    page.threads.iter().map(|t| t.id).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn forum_posts() {
    let world = World::start().await;
    let forum = forum(&world).await;
    let (mut alice, _) = world.device("alice").await;
    let (mut bob, _) = world.device("bob").await;
    let sid = alice.sid();
    let mut tags: Vec<TagId> = Vec::new();
    let mut policy = None;
    seen(&mut alice, "the forum and its tags", |d| {
        let row = d.view.channels.iter().find(|c| c.id == forum);
        if let Some(board) = row.and_then(|c| c.forum.as_ref()) {
            assert!(board.require_tag);
            tags = board.tags.iter().map(|t| t.id).collect();
        }
        policy = d.view.policies.as_ref().map(|p| p.upload.clone());
        !tags.is_empty() && policy.is_some()
    })
    .await;
    let [idea, bug] = tags[..] else {
        panic!("two tags: {tags:?}");
    };

    // One without a tag is refused.
    let new = |title: &str, tags: &[TagId], files: Vec<String>| NewPost {
        channel: forum,
        title: title.into(),
        content: "Please **add** it.".into(),
        files,
        tags: tags.to_vec(),
    };
    let refused = create(&alice, new("No tag", &[], Vec::new())).await;
    assert!(
        matches!(
            refused,
            PostOutcome::Refused {
                code: Some(WsErrorCode::BadRequest),
                ..
            }
        ),
        "{refused:?}"
    );

    let up = alice.h().uploads();
    let file = UploadFile {
        name: "plan.txt".into(),
        data: UploadData::Bytes(Arc::from(&b"a plan"[..])),
    };
    up.add(sid, forum, file, &policy.unwrap(), Some(true))
        .unwrap();
    until("plan.txt uploaded", || {
        up.post_files(sid, forum, false) != PostFiles::Uploading
    })
    .await;
    let PostFiles::Ready(files) = up.post_files(sid, forum, false) else {
        panic!("not uploaded");
    };
    let made = create(&alice, new("Dark mode", &[idea], files)).await;
    let PostOutcome::Created {
        post: Some(dark),
        skipped,
    } = made
    else {
        panic!("not created: {made:?}");
    };
    assert!(skipped.is_empty());
    up.end_post(sid, forum, true, &skipped);
    let made = create(&bob, new("Crash on start", &[bug], Vec::new())).await;
    let PostOutcome::Created {
        post: Some(crash), ..
    } = made
    else {
        panic!("not created: {made:?}");
    };

    // Who did not write it reads its tags and how it opens. Changes reach
    // those who have the forum open.
    bob.h().navigate(VisiblePanes {
        session_id: Some(bob.sid()),
        main_channel: Some(forum),
        window_focused: true,
        ..VisiblePanes::default()
    });
    let newest = ThreadQuery {
        sort: ForumSort::Created,
        ..ThreadQuery::default()
    };
    let all = page(&bob, forum, newest.clone()).await;
    assert_eq!(ids(&all), [crash, dark]);
    seen(&mut bob, "the post", |d| {
        let row = d.view.threads.iter().find(|t| t.id == dark);
        let post = row.and_then(|t| t.post.as_ref());
        let opening = post.and_then(|p| p.opening.as_ref());
        post.is_some_and(|p| *p.tags == [idea])
            && opening.is_some_and(|o| o.has_files && o.preview.text() == "Please add it.")
    })
    .await;
    let first = ThreadQuery {
        limit: Some(1),
        ..newest.clone()
    };
    let top = page(&bob, forum, first.clone()).await;
    assert_eq!((ids(&top), top.has_more), (vec![crash], true));
    let next = ThreadQuery {
        before: Some(top.next_before),
        ..first
    };
    assert_eq!(ids(&page(&bob, forum, next).await), [dark]);
    let bugs = ThreadQuery {
        tags: vec![bug],
        ..newest
    };
    assert_eq!(ids(&page(&bob, forum, bugs).await), [crash]);

    let both = ThreadAction::Update {
        thread: dark,
        name: None,
        archived: None,
        locked: None,
        auto_archive_minutes: None,
        tags: Some(vec![idea, bug]),
    };
    done(alice.h().thread_action(sid, both)).await;
    seen(&mut bob, "both tags", |d| {
        let row = d.view.threads.iter().find(|t| t.id == dark);
        (row.and_then(|t| t.post.as_ref())).is_some_and(|p| p.tags.len() == 2)
    })
    .await;

    // The owner renames a tag, adds one and drops the rule; who may not
    // manage channels is refused.
    let (owner, _) = world.device("owner").await;
    let write = |id: Option<TagId>, name: &str| ForumTagWrite {
        id,
        name: name.into(),
        emoji: String::new(),
    };
    let settings = ForumSettings {
        tags: vec![write(Some(bug), "Crash"), write(None, "Done")],
        require_tag: false,
        auto_archive_minutes: 4320,
    };
    let saved = alice.h().save_forum_settings(sid, forum, settings.clone());
    assert_eq!(saved.await, Err(ForumSettingsError::Forbidden));
    let saved = (owner.h()).save_forum_settings(owner.sid(), forum, settings);
    assert_eq!(saved.await, Ok(()));
    seen(&mut alice, "the new tags and rules", |d| {
        let row = d.view.channels.iter().find(|c| c.id == forum);
        row.and_then(|c| c.forum.as_ref()).is_some_and(|board| {
            let names: Vec<&str> = board.tags.iter().map(|t| &*t.name).collect();
            names == ["Crash", "Done"]
                && board.tags[0].id == bug
                && !board.require_tag
                && board.auto_archive_minutes == 4320
        })
    })
    .await;

    for device in [alice, bob, owner] {
        device.assert_protocol_clean();
        device.shutdown().await;
    }
}
