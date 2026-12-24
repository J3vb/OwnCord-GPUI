//! Every action the app can ask of the server, through the client's own
//! REST and socket code. `every_action_has_a_scenario` fails when a new one
//! is added without appearing here.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use owncord_client::types::{
    ActionOutcome, MessageAction, MessageSticker, PicturePlace, PresenceChange, ReplyTo,
    SearchRequest, ThreadAction, ThreadQuery,
};
use owncord_client::uploads::{UploadData, UploadFile, UploadState};
use owncord_client::{DmPrivacy, ProfileChanges};
use owncord_core::{CallAction, WindowKey};
use owncord_proto::payloads::{ReactionAction, UserStatus};
use owncord_proto::{ChannelId, MessageId, UserId, WsErrorCode};
use tokio::sync::oneshot;

use crate::harness::{Device, Seeded, Server, password_sign_in, post, until};

pub(super) struct World {
    pub(super) server: Server,
    pub(super) seeded: Seeded,
}

impl World {
    pub(super) async fn start() -> Self {
        Self::on(Server::start().await).await
    }

    pub(super) async fn on(server: Server) -> Self {
        let seeded = server.seed().await;
        Self { server, seeded }
    }

    pub(super) async fn device(&self, name: &'static str) -> (Device, UserId) {
        let t = self.server.transport(self.server.port).await;
        let token = password_sign_in(&t, name).await;
        let me = t.get("/api/v1/auth/me", Some(&token), None).await.unwrap();
        let me: serde_json::Value = serde_json::from_slice(&me).unwrap();
        let me = UserId::new(me["id"].as_i64().unwrap()).unwrap();
        let mut device = Device::new(name);
        device.connect(t, token, self.seeded.general).await;
        (device, me)
    }

    /// The owner's device (every seeded account has the same password).
    async fn owner(&self) -> (Device, UserId) {
        self.device("owner").await
    }
}

#[track_caller]
pub fn done(
    rx: Result<oneshot::Receiver<ActionOutcome>, owncord_client::ClientError>,
) -> impl Future<Output = ()> {
    let at = std::panic::Location::caller();
    async move {
        let outcome = rx.unwrap().await.unwrap();
        assert_eq!(outcome, ActionOutcome::Done, "at {at}");
    }
}

/// A moderator's mute or deafen of the fake engine: the server takes the
/// request, then finds no such participant in LiveKit and says so.
async fn understood(rx: Result<oneshot::Receiver<ActionOutcome>, owncord_client::ClientError>) {
    let outcome = rx.unwrap().await.unwrap();
    let no_participant = ActionOutcome::Refused(Some(WsErrorCode::Internal));
    assert!(
        outcome == ActionOutcome::Done || outcome == no_participant,
        "{outcome:?}"
    );
}

pub(super) async fn seen(device: &mut Device, what: &str, mut f: impl FnMut(&Device) -> bool) {
    until(&format!("{}: {what}", device.name), || {
        device.pump();
        f(device)
    })
    .await;
}

/// Sends `text` and answers its server id once delivered.
async fn say(device: &mut Device, channel: ChannelId, text: &str) -> MessageId {
    device.send(channel, text).await;
    device.wait_delivered(channel, text).await;
    device.with_content(channel, text)[0].server_id().unwrap()
}

/// The waiting request `from` sent, as `device` sees it.
async fn request_from(device: &mut Device, from: UserId) -> owncord_proto::DmRequestId {
    let mut found = None;
    seen(device, "a message request", |d| {
        found = d
            .view
            .dm_requests
            .iter()
            .find(|r| r.sender.id == from)
            .map(|r| r.id);
        found.is_some()
    })
    .await;
    found.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn direct_messages_and_groups() {
    let world = World::start().await;
    let (mut alice, alice_id) = world.device("alice").await;
    let (mut bob, bob_id) = world.device("bob").await;
    let (mut owner, owner_id) = world.owner().await;
    let mut carol = None;
    seen(&mut owner, "carol among the members", |d| {
        let mut members = d.view.members.values();
        carol = members.find(|m| &*m.username == "carol").map(|m| m.id);
        carol.is_some()
    })
    .await;
    let carol_id = carol.unwrap();

    // A first message from a stranger waits as a request.
    let dm = alice.h().open_dm(alice.sid(), bob_id).await.unwrap();
    alice.send(dm, "hi bob").await;
    let request = request_from(&mut bob, alice_id).await;
    let opened = bob.h().accept_dm_request(bob.sid(), request).await.unwrap();
    assert_eq!(opened, dm);

    let (dave, dave_id) = world.device("dave").await;
    let from_dave = dave.h().open_dm(dave.sid(), bob_id).await.unwrap();
    dave.send(from_dave, "a question").await;
    let request = request_from(&mut bob, dave_id).await;
    bob.h().ignore_dm_request(bob.sid(), request).await.unwrap();

    let from_owner = owner.h().open_dm(owner.sid(), alice_id).await.unwrap();
    owner.send(from_owner, "another question").await;
    let request = request_from(&mut alice, owner_id).await;
    alice
        .h()
        .delete_dm_request(alice.sid(), request)
        .await
        .unwrap();

    let from_bob = bob.h().open_dm(bob.sid(), owner_id).await.unwrap();
    bob.send(from_bob, "and one from me").await;
    let request = request_from(&mut owner, bob_id).await;
    owner
        .h()
        .block_dm_request(owner.sid(), request)
        .await
        .unwrap();
    let blocked = owner.h().blocked_users(owner.sid()).await.unwrap();
    assert_eq!(blocked, [bob_id]);
    owner.h().unblock(owner.sid(), bob_id).await.unwrap();

    alice.h().read_requests(alice.sid()).unwrap();
    alice.h().close_dm(alice.sid(), dm).await.unwrap();

    let group = alice
        .h()
        .create_group_dm(alice.sid(), vec![bob_id, owner_id], String::new())
        .await
        .unwrap();
    let h = alice.h();
    let sid = alice.sid();
    h.rename_group_dm(sid, group, "Us".into()).await.unwrap();
    seen(&mut bob, "the group's name", |d| {
        d.view.dms.iter().any(|g| g.id == group && &*g.name == "Us")
    })
    .await;
    h.add_group_members(sid, group, vec![carol_id])
        .await
        .unwrap();
    h.remove_group_member(sid, group, carol_id).await.unwrap();
    h.transfer_group_owner(sid, group, bob_id).await.unwrap();
    seen(&mut bob, "the group is theirs", |d| {
        d.view
            .dms
            .iter()
            .any(|g| g.id == group && g.owner == Some(bob_id))
    })
    .await;
    bob.h().remove_group_icon(bob.sid(), group).await.unwrap();
    owner.h().close_dm(owner.sid(), group).await.unwrap();

    for device in [alice, bob, owner, dave] {
        device.assert_protocol_clean();
        device.shutdown().await;
    }
}

/// A picture of 8 by 8 pixels in one colour.
const PNG: &[u8; 74] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x08\0\0\0\x08\x08\x02\0\0\0\
    \x4b\x6d\x29\xdc\0\0\0\x11IDAT\x78\xda\x63\x30\x4e\x9b\x89\x15\x31\x0c\x2d\x09\0\
    \xca\xfb\x4c\x81\x7d\x0d\xb8\xb5\0\0\0\0IEND\xae\x42\x60\x82";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn profile_privacy_and_presence() {
    let world = World::start().await;
    let (mut alice, alice_id) = world.device("alice").await;
    let (mut bob, bob_id) = world.device("bob").await;
    let h = alice.h();
    let sid = alice.sid();

    let both = DmPrivacy {
        allow_member_dms: true,
        message_requests: true,
    };
    assert_eq!(h.dm_privacy(sid).await.unwrap(), both);
    let neither = DmPrivacy {
        allow_member_dms: false,
        message_requests: false,
    };
    assert_eq!(h.set_dm_privacy(sid, neither).await.unwrap(), neither);
    assert_eq!(h.dm_privacy(sid).await.unwrap(), neither);

    assert!(h.blocked_users(sid).await.unwrap().is_empty());
    h.block(sid, bob_id).await.unwrap();
    assert_eq!(h.blocked_users(sid).await.unwrap(), [bob_id]);
    h.unblock(sid, bob_id).await.unwrap();
    assert!(h.blocked_users(sid).await.unwrap().is_empty());

    assert_eq!(h.note(sid, bob_id).await.unwrap(), "");
    let note = "met on the hike".to_owned();
    assert_eq!(h.set_note(sid, bob_id, note.clone()).await.unwrap(), note);
    assert_eq!(h.note(sid, bob_id).await.unwrap(), note);
    let theirs = bob.h().note(bob.sid(), alice_id).await.unwrap();
    assert_eq!(theirs, "", "a note is its writer's own");

    // A newcomer's `member_join` follows their connect by a moment and holds
    // the profile as it was then, so the change waits for it.
    seen(&mut alice, "bob online", |d| {
        d.view
            .presence
            .get(&bob_id)
            .is_some_and(|p| p.status == UserStatus::Online)
    })
    .await;

    let changes = ProfileChanges {
        display_name: Some("Alice A".into()),
        about: Some("Here to test.".into()),
        banner_color: Some("#336699".into()),
    };
    h.update_profile(sid, changes).await.unwrap();
    seen(&mut bob, "the new name", |d| {
        d.view
            .members
            .get(&alice_id)
            .is_some_and(|m| m.display_name.as_deref() == Some("Alice A"))
    })
    .await;

    let png: Arc<[u8]> = Arc::from(*PNG);
    let up = h.uploads();
    for place in [PicturePlace::Avatar, PicturePlace::Banner] {
        up.set_picture(sid, place, Some(Arc::clone(&png)))
            .await
            .unwrap();
    }
    seen(&mut bob, "the pictures", |d| {
        (d.view.members.get(&alice_id)).is_some_and(|m| m.avatar.is_some() && m.banner.is_some())
    })
    .await;
    up.set_picture(sid, PicturePlace::Avatar, None)
        .await
        .unwrap();
    seen(&mut bob, "the picture gone", |d| {
        (d.view.members.get(&alice_id)).is_some_and(|m| m.avatar.is_none())
    })
    .await;

    let in_an_hour = jiff::Timestamp::now().as_millisecond() + 3_600_000;
    let busy = PresenceChange {
        status: Some(UserStatus::Dnd),
        custom_status: Some("busy".into()),
        clear_at_ms: Some(in_an_hour),
        ..PresenceChange::default()
    };
    h.set_presence(sid, busy).unwrap();
    seen(&mut bob, "the status", |d| {
        d.view.presence.get(&alice_id).is_some_and(|p| {
            p.status == UserStatus::Dnd && p.custom_status.as_deref() == Some("busy")
        })
    })
    .await;

    for device in [alice, bob] {
        device.assert_protocol_clean();
        device.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn messages_threads_and_pins() {
    let world = World::start().await;
    let general = world.seeded.general;
    let window = WindowKey(general);
    let (mut alice, alice_id) = world.device("alice").await;
    let (mut bob, _) = world.device("bob").await;
    let (owner, _) = world.owner().await;
    let h = alice.h();
    let sid = alice.sid();

    h.typing(sid, general).unwrap();
    seen(&mut bob, "alice types", |d| {
        d.view
            .typing
            .get(&general)
            .is_some_and(|t| t.contains(&alice_id))
    })
    .await;

    let first = say(&mut alice, general, "hello from alice").await;
    let second = say(&mut alice, general, "a second one").await;
    bob.wait_delivered(general, "a second one").await;
    let reply = ReplyTo {
        id: first,
        ping: true,
    };
    let ticket = bob
        .h()
        .send_reply(bob.sid(), general, "a reply".into(), reply)
        .unwrap();
    ticket.result.await.unwrap().unwrap();

    let edit = MessageAction::Edit {
        content: "hello again from alice".into(),
    };
    done(h.message_action(sid, general, first, edit)).await;
    bob.wait_delivered(general, "hello again from alice").await;
    for action in [
        ReactionAction::Add,
        ReactionAction::Remove,
        ReactionAction::Add,
    ] {
        let react = MessageAction::React {
            emoji: "👍".into(),
            action,
        };
        done(bob.h().message_action(bob.sid(), general, first, react)).await;
    }
    let users = h.load_reaction_users(sid, general, first, "👍").unwrap();
    assert_eq!(users.await.unwrap().unwrap().len(), 1);
    let pin = MessageAction::Pin { pinned: true };
    done(owner.h().message_action(owner.sid(), general, first, pin)).await;
    let pins = h.load_pins(sid, general).unwrap().await.unwrap().unwrap();
    assert_eq!(pins.len(), 1);
    let one = h.load_message(sid, general, second).unwrap();
    assert!(one.await.unwrap().is_ok_and(|m| m.is_some()));
    done(
        bob.h()
            .message_action(bob.sid(), general, second, MessageAction::MarkUnread),
    )
    .await;
    bob.h().mark_read(bob.sid(), vec![general]).unwrap();
    bob.h().mark_seen(bob.sid(), general, second).unwrap();
    bob.h().mark_server_read(bob.sid()).unwrap();

    let create = ThreadAction::Create {
        channel: general,
        message: first,
        name: "Greetings".into(),
        auto_archive_minutes: None,
    };
    done(h.thread_action(sid, create)).await;
    let mut thread = None;
    seen(&mut alice, "the thread", |d| {
        thread = d
            .view
            .threads
            .iter()
            .find(|t| &*t.name == "Greetings")
            .map(|t| t.id);
        thread.is_some()
    })
    .await;
    let thread = thread.unwrap();
    let update = ThreadAction::Update {
        thread,
        name: Some("Hellos".into()),
        archived: None,
        locked: None,
        auto_archive_minutes: None,
        tags: None,
    };
    done(h.thread_action(sid, update)).await;
    for follow in [true, false] {
        let follow = ThreadAction::Follow { thread, follow };
        done(bob.h().thread_action(bob.sid(), follow)).await;
    }
    let open = ThreadQuery::default();
    let page = h.load_threads(sid, general, open).unwrap().await;
    assert!(page.is_ok_and(|p| p.is_ok()));
    h.load_thread(sid, thread).unwrap().await.unwrap();
    done(
        owner
            .h()
            .thread_action(owner.sid(), ThreadAction::Delete { thread }),
    )
    .await;

    done(h.set_sidebar_pin(sid, general, true)).await;
    done(h.set_sidebar_pin(sid, general, false)).await;

    let search = SearchRequest::new("hello");
    let found = h.search(sid, search).unwrap().await.unwrap();
    assert!(!found.results.is_empty());
    h.load_older(sid, window).unwrap();
    h.jump_to_message(sid, window, first).unwrap();
    h.load_newer(sid, window).unwrap();
    h.jump_to_present(sid, window).unwrap();
    h.release_history(sid, window).unwrap();

    done(h.message_action(sid, general, second, MessageAction::Delete)).await;
    seen(&mut bob, "the delete", |d| {
        d.view
            .windows
            .get(&window)
            .is_some_and(|rows| rows.iter().all(|r| &*r.content != "a second one"))
    })
    .await;

    for device in [alice, bob, owner] {
        device.assert_protocol_clean();
        device.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn files_up_and_down() {
    let world = World::start().await;
    let general = world.seeded.general;
    let (mut alice, _) = world.device("alice").await;
    let h = alice.h();
    let sid = alice.sid();
    let mut policy = None;
    seen(&mut alice, "the policies", |d| {
        policy = d.view.policies.as_ref().map(|p| p.upload.clone());
        policy.is_some()
    })
    .await;
    let policy = policy.unwrap();

    let bytes: Arc<[u8]> = Arc::from(b"a file of a few bytes".as_slice());
    let file = |name: &str| UploadFile {
        name: name.to_owned(),
        data: UploadData::Bytes(Arc::clone(&bytes)),
    };
    let up = h.uploads();
    let uploaded = |name: &'static str| {
        let up = up.clone();
        async move {
            until(&format!("{name} uploaded"), || {
                up.draft(sid, general)
                    .iter()
                    .all(|i| i.state == UploadState::Done)
            })
            .await;
        }
    };

    // A file taken off the draft is withdrawn from the server.
    let gone = up
        .add(sid, general, file("gone.txt"), &policy, Some(true))
        .unwrap();
    uploaded("gone.txt").await;
    up.remove(sid, gone);

    up.add(sid, general, file("kept.txt"), &policy, Some(true))
        .unwrap();
    uploaded("kept.txt").await;
    up.send(sid, general, "with a file".into(), None)
        .unwrap()
        .await
        .unwrap()
        .unwrap();
    // The acknowledgement makes the row delivered; its file gets an address
    // with the message the server sends to everyone (G-851).
    let mut found = None;
    until("the file with its address", || {
        let rows = alice.with_content(general, "with a file");
        let file = rows.first().and_then(|r| r.attachments.first().cloned());
        found = file.and_then(|f| f.url.clone().map(|url| (f, url)));
        found.is_some()
    })
    .await;
    let (attachment, path) = found.unwrap();

    let reply = h.media_fetch().fetch(sid, path, 1024).await.unwrap();
    assert_eq!(&reply.bytes[..], &bytes[..]);
    let dest: PathBuf = std::env::temp_dir().join(format!("owncord-{}.txt", attachment.id));
    let written = h
        .file_saver()
        .save(
            sid,
            attachment.id.clone(),
            dest.clone(),
            Arc::new(AtomicU64::new(0)),
        )
        .await
        .unwrap();
    assert_eq!(written, bytes.len() as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), &bytes[..]);
    std::fs::remove_file(dest).unwrap();

    alice.assert_protocol_clean();
    alice.shutdown().await;
}

/// The admin's upload of a sticker, which this client has no screen for.
async fn add_sticker(server: &Server, admin: &secrecy::SecretString, name: &str) {
    use secrecy::ExposeSecret as _;

    let png = PNG.to_vec();
    let file = std::env::temp_dir().join(format!("owncord-sticker-{}.png", server.port));
    std::fs::write(&file, png).unwrap();
    let status = tokio::process::Command::new("curl")
        .args(["--silent", "--show-error", "--fail", "--insecure"])
        .args(["--noproxy", "*", "--output", "/dev/null"])
        .arg("--header")
        .arg(format!("Authorization: Bearer {}", admin.expose_secret()))
        .args(["--form", &format!("name={name}"), "--form"])
        .arg(format!("file=@{}", file.display()))
        .arg(format!("https://127.0.0.1:{}/api/v1/stickers", server.port))
        .status()
        .await
        .unwrap();
    std::fs::remove_file(file).unwrap();
    assert!(status.success(), "the server refused the sticker");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_new_sticker_can_be_sent_and_answered_with() {
    let world = World::start().await;
    let general = world.seeded.general;
    let (mut alice, _) = world.device("alice").await;
    let (mut bob, _) = world.device("bob").await;
    let asked = say(&mut bob, general, "how are you?").await;

    let t = world.server.transport(world.server.port).await;
    let admin = password_sign_in(&t, "owner").await;
    add_sticker(&world.server, &admin, "Wave").await;
    let mut wave = None;
    seen(&mut alice, "the new sticker", |d| {
        wave = d.view.stickers.first().map(|s| MessageSticker {
            id: Some(s.id),
            name: s.name.to_string(),
        });
        wave.is_some()
    })
    .await;
    let wave = wave.unwrap();

    let to = ReplyTo {
        id: asked,
        ping: false,
    };
    let ticket = alice
        .h()
        .send_sticker(alice.sid(), general, wave.clone(), Some(to))
        .unwrap();
    ticket.result.await.unwrap().unwrap();
    // The row the client makes from the answer reads as the server's.
    alice.wait_delivered(general, "[Sticker: Wave]").await;
    bob.wait_delivered(general, "[Sticker: Wave]").await;
    for device in [&mut alice, &mut bob] {
        let row = Arc::clone(&device.with_content(general, "[Sticker: Wave]")[0]);
        assert_eq!(row.sticker.as_ref(), Some(&wave));
        assert_eq!(row.reply.as_ref().map(|r| r.id), Some(asked));
    }

    for device in [alice, bob] {
        device.assert_protocol_clean();
        device.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn calls_and_voice_moderation() {
    let world = World::on(Server::start_with_voice().await).await;
    let voice = world.seeded.voice;
    let (mut alice, alice_id) = world.device("alice").await;
    let (mut bob, bob_id) = world.device("bob").await;
    let (mut owner, _) = world.owner().await;

    // A second voice channel to move somebody into.
    let t = world.server.transport(world.server.port).await;
    let admin = password_sign_in(&t, "owner").await;
    let made = post(
        &t,
        "/admin/api/channels",
        &serde_json::json!({"name": "side-room", "type": "voice"}),
        Some(&admin),
    )
    .await;
    let side = ChannelId::new(made["id"].as_i64().unwrap()).unwrap();

    let in_voice = |d: &Device, user: UserId, ch: ChannelId| {
        d.view
            .voice
            .iter()
            .any(|v| v.user_id == user && v.channel_id == ch)
    };

    alice.h().join_voice(alice.sid(), voice).unwrap();
    seen(&mut owner, "alice in voice", |d| {
        in_voice(d, alice_id, voice)
    })
    .await;

    alice.h().set_voice_muted(true);
    seen(&mut owner, "alice muted", |d| {
        d.view
            .voice
            .iter()
            .any(|v| v.user_id == alice_id && v.muted)
    })
    .await;
    alice.h().set_voice_muted(false);
    alice.h().set_voice_deafened(true);
    alice.h().set_voice_deafened(false);
    alice.h().set_voice_camera(true);
    alice.h().set_voice_camera(false);
    alice.h().set_voice_watching(vec![bob_id]);
    alice.h().listen_to_music(Some(bob_id));
    alice.h().listen_to_music(None);

    let status = CallAction::Status {
        channel: voice,
        status: "testing".into(),
    };
    done(alice.h().call_action(alice.sid(), status)).await;
    let oh = owner.h();
    let os = owner.sid();
    for on in [true, false] {
        let mute = CallAction::Mute {
            channel: voice,
            user: alice_id,
            muted: on,
        };
        understood(oh.call_action(os, mute)).await;
        let deafen = CallAction::Deafen {
            channel: voice,
            user: alice_id,
            deafened: on,
        };
        understood(oh.call_action(os, deafen)).await;
    }
    let to = CallAction::Move {
        user: alice_id,
        to: side,
    };
    done(oh.call_action(os, to)).await;
    seen(&mut owner, "alice moved", |d| in_voice(d, alice_id, side)).await;
    done(oh.call_action(os, CallAction::Disconnect { user: alice_id })).await;
    seen(&mut owner, "alice out", |d| !in_voice(d, alice_id, side)).await;

    // A DM call: ring, then decline.
    let dm = alice.h().open_dm(alice.sid(), bob_id).await.unwrap();
    alice.send(dm, "can I call?").await;
    let request = request_from(&mut bob, alice_id).await;
    bob.h().accept_dm_request(bob.sid(), request).await.unwrap();
    alice.h().join_voice(alice.sid(), dm).unwrap();
    seen(&mut alice, "in the DM's call", |d| {
        in_voice(d, alice_id, dm)
    })
    .await;
    done(
        alice
            .h()
            .call_action(alice.sid(), CallAction::Ring { channel: dm }),
    )
    .await;
    seen(&mut bob, "the ring", |d| d.view.calls.incoming.is_some()).await;
    done(
        bob.h()
            .call_action(bob.sid(), CallAction::Decline { channel: dm }),
    )
    .await;
    // Told to this device only; no frame.
    done(
        bob.h()
            .call_action(bob.sid(), CallAction::Answered { channel: dm }),
    )
    .await;
    alice.h().leave_voice(alice.sid());

    for device in [alice, bob, owner] {
        device.assert_protocol_clean();
        device.shutdown().await;
    }
}

/// Client actions that never reach the server, or that another scenario
/// cannot drive without a second machine.
const NOT_A_SERVER_ACTION: &[&str] = &[
    "keep_draft",
    "drafts",
    "retry_message",
    "discard_message",
    "set_voice_security",
    "peer_volumes_imported",
    "video",
    "set_peer_volume",
    "set_peer_muted",
    "set_shared_sound_muted",
    "peer_sound",
    "trusted_keys",
    "confirm_peer_key",
    "forget_peer_key",
    "take_voice_notices",
    // A join with a password takes the path of a join without one.
    "join_voice_with_password",
    "cancel_voice_join",
    // Shared sounds go through the media server; the interop tests hear them
    // there.
    "share_sound",
    "sound_apps",
    "set_shared_sound",
    "shared_sound",
    // The server hears of a shared screen once its pictures go out; the interop
    // tests share one through a real server.
    "desktop_picks_screen",
    "screen_previews",
    "screen_previews_show",
    "share_screen",
    "shareable_screens",
];

#[test]
fn every_action_has_a_scenario() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    // A Windows checkout ends its lines with CRLF (G-788).
    let read = |path: &str| {
        let source = std::fs::read_to_string(root.join(path)).unwrap();
        source.replace("\r\n", "\n")
    };
    let scenarios = concat!(
        include_str!("actions.rs"),
        include_str!("channels.rs"),
        include_str!("forums.rs"),
        include_str!("forward.rs"),
        include_str!("polls.rs"),
        include_str!("sign_in.rs"),
        include_str!("connection.rs"),
        include_str!("account.rs"),
        include_str!("media.rs"),
        include_str!("shapes.rs"),
        include_str!("../harness/mod.rs"),
        include_str!("../harness/device.rs"),
        include_str!("../harness/livekit.rs"),
    );

    let mut missing = BTreeSet::new();
    for file in [
        "channels", "dms", "forums", "profile", "messages", "voice", "polls", "forward",
    ] {
        let source = read(&format!("owncord-client/src/client/{file}.rs"));
        for line in source.lines() {
            let Some(rest) = line
                .strip_prefix("    pub fn ")
                .or_else(|| line.strip_prefix("    pub async fn "))
            else {
                continue;
            };
            let name = rest.split(['(', '<']).next().unwrap_or(rest);
            if !scenarios.contains(&format!(".{name}(")) && !NOT_A_SERVER_ACTION.contains(&name) {
                missing.insert(name.to_owned());
            }
        }
    }
    for (file, name) in [
        ("session/actions/pending", "MessageAction"),
        ("session/actions/pending", "CallAction"),
        ("session/actions/forward", "ForwardAction"),
        ("session/actions/polls", "PollAction"),
        ("session/actions/threads", "ThreadAction"),
    ] {
        let source = read(&format!("owncord-core/src/{file}.rs"));
        let body = source
            .split_once(&format!("pub enum {name} {{\n"))
            .and_then(|(_, rest)| rest.split_once("\n}\n"))
            .map(|(body, _)| body)
            .unwrap_or_else(|| panic!("no enum {name}"));
        for line in body.lines() {
            let Some(variant) = line.strip_prefix("    ") else {
                continue;
            };
            if !variant.starts_with(|c: char| c.is_ascii_uppercase()) {
                continue;
            }
            let variant = variant
                .split([' ', ',', '(', '{'])
                .next()
                .unwrap_or(variant);
            if !scenarios.contains(&format!("{name}::{variant}")) {
                missing.insert(format!("{name}::{variant}"));
            }
        }
    }
    assert!(missing.is_empty(), "no scenario for {missing:?}");
}
