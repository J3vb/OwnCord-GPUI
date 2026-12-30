//! Moderation and forums: the calls behind the Moderation Center, the user's
//! own standing, the two windows a chat opens, and a forum's posts.

use std::sync::Arc;

use feat_moderation::{MemberActions, ModerationActions, NoticeActions, StandingActions};
use feat_profiles::ProfileActions as _;
use gpui::{AppContext as _, Modifiers, TestAppContext, VisualTestContext, px, size};
use owncord_bridge::spawn_tokio;
use owncord_client::forums::{ForumSettings, ForumTagWrite};
use owncord_client::moderation::ReportFilter;
use owncord_client::types::{NewPost, PostOutcome, TagId, ThreadQuery, UploadPolicy};
use owncord_client::uploads::{PostFiles, UploadData, UploadFile};
use owncord_services::Person;
use owncord_ui::OverlayHost;
use owncord_viewmodel::Right;
use serde_json::{Value, json};

use crate::rig::{Rig, ch, grant, uid};

#[gpui::test]
fn each_moderation_part_asks_its_own_route(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (mods, here) = (&rig.mods, rig.here);
    rig.asks("GET /api/v1/users/me/moderation", &Value::Null, |cx| {
        let api = mods.standing(here, cx).unwrap();
        spawn_tokio(cx, async move { drop(api.history().await) })
    });
    let banned = "GET /api/v1/moderation/members/?limit=500&offset=0&banned=1";
    rig.asks(banned, &Value::Null, |cx| {
        let api = mods.members(here, cx).unwrap();
        spawn_tokio(cx, async move { drop(api.banned().await) })
    });
    rig.asks(
        "GET /api/v1/moderation/queue?state=open",
        &Value::Null,
        |cx| {
            let api = mods.api(here, cx).unwrap();
            let list = async move { drop(api.reports(ReportFilter::Open).await) };
            spawn_tokio(cx, list)
        },
    );
    rig.cx.update(|cx| mods.review_members(here, cx));
    let url = rig.cx.opened_url();
    assert_eq!(
        url.as_deref(),
        Some("https://chat.example:8443/admin#users")
    );
}

/// Every right on its own opens its own action, and no other.
#[gpui::test]
fn each_right_allows_its_own_action(cx: &mut TestAppContext) {
    for (right, allowed) in [
        (Right::MANAGE_MESSAGES, [true, false, false, false]),
        (Right::KICK_MEMBERS, [false, true, false, false]),
        (Right::BAN_MEMBERS, [false, false, true, false]),
        (Right::MANAGE_SERVER, [false, false, false, true]),
    ] {
        let rig = Rig::new(cx, |s| grant(s, right));
        let now = || {
            rig.cx.read(|cx| {
                let may = rig.mods.rights(rig.here, cx);
                let lock = rig.mods.may_lock_down(rig.here, cx);
                [may.remove, may.kick, may.ban, lock]
            })
        };
        rig.wait("the user's role", || now().contains(&true));
        assert_eq!(now(), allowed);
    }
}

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    vcx.run_until_parked();
    let at = vcx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} was not drawn"));
    vcx.simulate_click(at.center(), Modifiers::none());
    vcx.run_until_parked();
}

/// The two windows a chat opens name what they are about.
#[gpui::test]
fn a_report_and_a_purge_are_about_what_was_picked(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let rig = Rig::new(cx, |s| {
        s.post(1, 2, "rude");
    });
    let (chat, here) = (&rig.chat, rig.here);
    let window = rig.open_channel(1);
    let row = rig.cx.read(|cx| Arc::clone(&window.read(cx).rows()[0].row));
    let (overlay, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(900.), px(800.)), |_, cx| {
            cx.new(OverlayHost::new)
        });
    vcx.update(|window, cx| chat.report_message(&overlay, here, &row, window, cx));
    click(&mut vcx, "report-reason-0");
    let id = row.server_id().unwrap();
    rig.asks_after(
        "POST /api/v1/reports/",
        &json!({"target_type": "message", "target_id": id.to_string(), "reason": "spam", "detail": ""}),
        || click(&mut vcx, "report-confirm"),
    );
    rig.wait("the report to go", || {
        vcx.run_until_parked();
        vcx.debug_bounds("report").is_none()
    });
    vcx.update(|window, cx| {
        chat.purge_messages(&overlay, here, ch(2), "#random".into(), window, cx);
    });
    rig.asks_after(
        "POST /api/v1/channels/2/messages/purge",
        &json!({"limit": 50}),
        || click(&mut vcx, "mod-purge-confirm"),
    );
}

/// The Report of a profile card is about that member.
#[gpui::test]
fn a_profile_reports_its_member(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let rig = Rig::new(cx, |_| {});
    let who = Person {
        session: rig.here,
        user: uid(3),
    };
    let (overlay, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(900.), px(800.)), |_, cx| {
            cx.new(OverlayHost::new)
        });
    rig.wait("the report window", || {
        vcx.update(|window, cx| rig.people.report(who, &overlay, window, cx));
        vcx.run_until_parked();
        vcx.debug_bounds("report").is_some()
    });
    click(&mut vcx, "report-reason-0");
    rig.asks_after(
        "POST /api/v1/reports/",
        &json!({"target_type": "user", "target_id": "3", "reason": "spam", "detail": ""}),
        || click(&mut vcx, "report-confirm"),
    );
}

#[gpui::test]
fn a_forum_gets_its_posts_files_and_settings(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |s| {
        s.make_forum(2, &["Idea", "Bug"], false);
        s.add_post(2, 3, "Dark mode", &[1], "2026-12-20T10:00:00Z");
    });
    let (forums, here) = (&rig.forums, rig.here);
    assert!(Arc::ptr_eq(&forums.store(), &rig.client.settings()));
    let query = ThreadQuery::default();
    let page = rig.answer(|cx| forums.load_posts(here, ch(2), query, cx));
    assert_eq!(page.unwrap().threads.len(), 1);

    let policy = UploadPolicy {
        max_upload_bytes: 1000,
        blocked_extensions: Vec::new(),
        allowed_extensions: Vec::new(),
        thumbnails: false,
        staged_lifetime_seconds: Some(3600),
    };
    let attach = || {
        let file = UploadFile {
            name: "a.txt".into(),
            data: UploadData::Bytes(Arc::from(&b"0123"[..])),
        };
        let uploads = rig.client.uploads();
        uploads.add(here, ch(2), file, &policy, Some(true)).unwrap();
        let ready = || match forums.post_files(here, ch(2), false) {
            PostFiles::Ready(files) => Some(files),
            _ => None,
        };
        rig.wait("the upload", || ready().is_some());
        ready().unwrap()
    };
    let files = attach();
    let post = NewPost {
        channel: ch(2),
        title: "Light mode".into(),
        content: "please".into(),
        files: files.clone(),
        tags: vec![TagId::new(2).unwrap()],
    };
    let mut told = None;
    rig.sends(
        "forum_post_create",
        &json!({"channel_id": 2, "name": "Light mode", "content": "please",
            "attachments": files, "tag_ids": [2]}),
        |_| told = forums.create_post(here, post),
    );
    let mut told = told.unwrap();
    let outcome = rig.on_client(async move { told.recv().await });
    assert!(matches!(outcome, Some(PostOutcome::Created { .. })));
    forums.end_post(here, ch(2), true, &[]);
    assert!(rig.server.withdrawn_uploads().is_empty(), "the post has it");

    let files = attach();
    forums.end_post(here, ch(2), false, &[]);
    rig.wait("the file to go", || rig.server.withdrawn_uploads() == files);

    let settings = ForumSettings {
        tags: vec![ForumTagWrite {
            id: TagId::new(1),
            name: "Wish".into(),
            emoji: String::new(),
        }],
        require_tag: true,
        auto_archive_minutes: 4320,
    };
    rig.asks(
        "PUT /api/v1/moderation/channels/2/forum",
        &json!({"tags": [{"id": 1, "name": "Wish"}], "require_tag": true,
            "default_auto_archive_minutes": 4320}),
        |cx| forums.save_settings(here, ch(2), settings, cx),
    );
}
