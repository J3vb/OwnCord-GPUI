//! Messages, threads, polls, channels and the history window.

use gpui::{Entity, TestAppContext};
use owncord_client::channel_media::MediaQuery;
use owncord_client::invites::InviteCall;
use owncord_client::types::{
    ActionOutcome, ChannelOp, ClientMessageId, ForwardAction, JumpLanding, MessageAction,
    MessageId, MessageSticker, PollAction, ReplyTo, RowState, SavedDraft, SearchRequest,
    ThreadAction, ThreadQuery, WindowKey,
};
use owncord_viewmodel::{MessageWindow, WindowRow};
use serde_json::{Value, json};

use crate::rig::{ME, Rig, ch};

fn msg(id: i64) -> MessageId {
    MessageId::new(id).unwrap()
}

impl Rig {
    /// Shows `channel` in the main pane, and its first page.
    pub fn open_channel(&self, channel: i64) -> Entity<MessageWindow> {
        let window = self.cx.update(|cx| {
            self.models.update(cx, |m, cx| {
                m.navigator.update(cx, |n, cx| {
                    n.open_channel(self.here, ch(channel));
                    cx.notify();
                });
                m.window(WindowKey(ch(channel)), cx)
            })
        });
        self.wait("the first page", || self.rows(&window) > 0);
        window
    }

    fn rows(&self, window: &Entity<MessageWindow>) -> usize {
        self.cx.read(|cx| window.read(cx).len())
    }

    /// The oldest and newest stored message of `window`.
    fn ends(&self, window: &Entity<MessageWindow>) -> (i64, i64) {
        self.cx.read(|cx| {
            let rows = window.read(cx).rows();
            let id = |r: Option<&WindowRow>| r.and_then(|r| r.row.server_id()).unwrap().get();
            (id(rows.first()), id(rows.last()))
        })
    }

    /// The id of the message that failed in `window`, if one did.
    fn failed(&self, window: &Entity<MessageWindow>) -> Option<ClientMessageId> {
        self.cx.read(|cx| {
            let rows = window.read(cx).rows();
            let failed = rows
                .iter()
                .find(|r| matches!(r.row.state, RowState::Failed(_)))?;
            failed.row.client_message_id
        })
    }
}

#[gpui::test]
fn what_is_written_goes_to_its_channel(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |s| {
        s.post(1, 2, "first");
        s.set_assets(Vec::new(), vec![json!({"id": 5, "name": "wave"})]);
    });
    let (chat, here) = (&rig.chat, rig.here);
    let first = rig.server.message_ids(1)[0];
    let to = ReplyTo {
        id: msg(first),
        ping: true,
    };
    let sticker = MessageSticker {
        id: Some(5),
        name: "wave".into(),
    };
    rig.sends(
        "chat_send",
        &json!({"channel_id": 1, "content": "hello"}),
        |cx| chat.send_message(here, ch(1), "hello".into(), cx).unwrap(),
    );
    rig.sends(
        "chat_send",
        &json!({"channel_id": 1, "content": "yes", "reply_to": first, "reply_ping": true}),
        |cx| chat.send_reply(here, ch(1), "yes".into(), to, cx).unwrap(),
    );
    rig.sends(
        "chat_send",
        &json!({"channel_id": 2, "sticker_id": 5}),
        |cx| chat.send_sticker(here, ch(2), sticker, None, cx).unwrap(),
    );
    rig.sends("typing_start", &json!({"channel_id": 2}), |cx| {
        chat.typing(here, ch(2), cx);
    });
    let draft = SavedDraft {
        text: "later".into(),
        ..SavedDraft::default()
    };
    rig.cx
        .update(|cx| chat.keep_draft(here, ch(2), draft.clone(), cx));
    assert_eq!(rig.client.drafts(here), [(ch(2), draft)]);
}

/// "Try again" and "Delete" of a message that failed stand side by side.
#[gpui::test]
fn a_failed_message_is_sent_again_or_goes(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |s| {
        s.post(1, 2, "first");
    });
    let (chat, here) = (&rig.chat, rig.here);
    let window = rig.open_channel(1);
    let fail = || {
        rig.server.script(|s| s.refuse_sends = Some("FORBIDDEN"));
        let text = "not yet".to_owned();
        let _sent = rig.cx.update(|cx| chat.send_message(here, ch(1), text, cx));
        rig.wait("the refusal", || rig.failed(&window).is_some());
        rig.server.script(|s| s.refuse_sends = None);
        rig.failed(&window).unwrap()
    };
    let id = fail();
    let same = json!({"channel_id": 1, "client_message_id": id, "content": "not yet"});
    rig.sends("chat_send", &same, |cx| {
        chat.retry_message(here, id, cx);
    });
    rig.wait("the message", || rig.server.message_ids(1).len() == 2);
    rig.wait("its row", || rig.failed(&window).is_none());

    let id = fail();
    let sent = rig.server.client_frames("chat_send").len();
    rig.cx.update(|cx| chat.discard_message(here, id, cx));
    rig.wait("the row to go", || rig.rows(&window) == 2);
    assert_eq!(rig.server.client_frames("chat_send").len(), sent);
}

/// What the user does to a message, a poll, a thread or a channel; each
/// answer comes back.
#[gpui::test]
fn what_is_done_to_a_message_names_it(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |s| {
        s.post(1, ME, "mine");
        s.post(1, 2, "theirs");
        s.keep_sidebar_pins(ME, &[]);
        s.patch_channel(2, &json!({"nsfw": true}));
    });
    let (chat, here) = (&rig.chat, rig.here);
    let ids = rig.server.message_ids(1);
    let (mine, theirs) = (ids[0], ids[1]);
    let thread = rig.on_server(|s| s.add_thread(mine, ME, "mine too"));
    let _window = rig.open_channel(1);

    let edit = MessageAction::Edit {
        content: "better".into(),
    };
    let done = rig.answer(|cx| chat.message_action(here, ch(1), msg(mine), edit, cx));
    assert_eq!(done, Some(ActionOutcome::Done));
    assert_eq!(rig.server.content(mine).as_deref(), Some("better"));

    let vote = PollAction::Vote {
        message: msg(theirs),
        answers: vec![2],
    };
    rig.sends(
        "poll_vote",
        &json!({"message_id": theirs, "answer_ids": [2]}),
        |cx| chat.poll_action(here, vote, cx),
    );

    let id = rig.answer(|cx| chat.new_message_id(here, cx)).unwrap();
    rig.sends(
        "chat_forward",
        &json!({"message_id": theirs, "channel_id": 2, "client_message_id": id}),
        |cx| {
            let copy = ForwardAction::Copy {
                message: msg(theirs),
                to: ch(2),
                id,
            };
            chat.forward(here, copy, cx)
        },
    );

    let follow = ThreadAction::Follow {
        thread: ch(thread),
        follow: false,
    };
    let done = rig.answer(|cx| chat.thread_action(here, follow, cx));
    assert_eq!(done, Some(ActionOutcome::Done));
    assert!(!rig.server.follows(ME, thread));

    let done = rig.answer(|cx| chat.set_sidebar_pin(here, ch(2), true, cx));
    assert_eq!(done, Some(ActionOutcome::Done));
    assert_eq!(
        rig.server.client_frames("sidebar_pin")[0]["payload"],
        json!({"channel_id": 2, "pinned": true})
    );

    let agreed = rig.answer(|cx| chat.set_age_consent(here, ch(2), true, cx));
    assert_eq!((agreed, rig.server.consents()), (Ok(()), vec![(2, true)]));

    let op = ChannelOp::DeleteChannel { channel: ch(2) };
    let managed = rig.answer(|cx| chat.manage_channels(here, op.clone(), cx));
    assert_eq!((managed, rig.server.managed()), (Ok(()), vec![op]));
}

/// What the side panels and menus read.
#[gpui::test]
fn what_a_panel_reads_is_its_channels(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |s| {
        let one = s.post(1, 2, "look");
        s.add_thread(one, 2, "side talk");
        s.react(one, 3, "👍", true);
        s.post(2, 2, "elsewhere");
    });
    let (chat, here) = (&rig.chat, rig.here);
    let one = rig.server.message_ids(1)[0];

    let query = ThreadQuery::default();
    let page = rig.answer(|cx| chat.load_threads(here, ch(1), query, cx));
    let thread = page.unwrap().threads[0].id;
    let opened = rig.answer(|cx| chat.load_thread(here, thread, cx));
    assert_eq!(opened, JumpLanding::Found);

    let row = rig.answer(|cx| chat.load_message(here, ch(1), msg(one), cx));
    assert_eq!(&*row.unwrap().content, "look");
    let users = rig.answer(|cx| chat.load_reaction_users(here, ch(1), msg(one), "👍", cx));
    assert_eq!(users.unwrap()[0].id.get(), 3);

    let pin = MessageAction::Pin { pinned: true };
    let _ = rig.answer(|cx| chat.message_action(here, ch(1), msg(one), pin, cx));
    let pins = rig.answer(|cx| chat.load_pins(here, ch(1), cx)).unwrap();
    assert_eq!(pins.len(), 1);

    let found = rig.answer(|cx| chat.search(here, SearchRequest::new("elsewhere"), cx));
    assert_eq!(found.unwrap().results.len(), 1);
    assert!(rig.server.searches()[0].contains("elsewhere"));

    let query = MediaQuery::default();
    rig.asks(
        "GET /api/v1/channels/2/media?kind=media&order=newest&limit=60",
        &Value::Null,
        |cx| chat.load_media(here, ch(2), query.clone(), cx),
    );
    rig.asks(
        "GET /api/v1/channels/2/media/months?kind=media",
        &Value::Null,
        |cx| chat.load_media_months(here, ch(2), query.clone(), cx),
    );
    rig.asks("GET /api/v1/users/me/storage", &Value::Null, |cx| {
        chat.load_storage(here, cx)
    });
    let new = InviteCall::Create {
        hours: 24,
        max_uses: 3,
    };
    rig.asks(
        "POST /api/v1/invites",
        &json!({"expires_in_hours": 24, "max_uses": 3}),
        |cx| chat.invites(here, new, cx),
    );
}

/// The ends of the history the window holds, after each step of the reader.
#[gpui::test]
fn the_reader_moves_through_the_history(cx: &mut TestAppContext) {
    const ALL: i64 = 700;
    let rig = Rig::new(cx, |s| {
        for n in 0..ALL {
            s.post(2, 2, &format!("line {n}"));
        }
    });
    let (chat, here) = (&rig.chat, rig.here);
    let ids = rig.server.message_ids(2);
    let (oldest, newest) = (ids[0], *ids.last().unwrap());
    let window = rig.open_channel(2);
    let key = WindowKey(ch(2));
    while rig.ends(&window).0 > oldest {
        let before = rig.ends(&window).0;
        rig.cx.update(|cx| chat.load_older(here, key, cx));
        rig.wait("an older page", || rig.ends(&window).0 < before);
    }
    rig.cx.update(|cx| chat.release_history(here, key, cx));
    rig.wait("the oldest rows to go", || rig.ends(&window).0 > oldest);
    assert_eq!(rig.ends(&window).1, newest);

    rig.cx
        .update(|cx| chat.jump_to_message(here, key, msg(oldest), cx));
    rig.wait("the jump", || rig.ends(&window).0 == oldest);
    assert_eq!(rig.server.arounds(), [(2, oldest)]);
    let last = rig.ends(&window).1;
    assert!(last < newest);
    rig.cx.update(|cx| chat.load_newer(here, key, cx));
    rig.wait("a newer page", || rig.ends(&window).1 > last);
    assert!(rig.ends(&window).1 < newest);
    rig.cx.update(|cx| chat.jump_to_present(here, key, cx));
    rig.wait("the present", || rig.ends(&window).1 == newest);
}

/// What counts as read, and a connection asked whether it lives.
#[gpui::test]
fn what_is_read_is_told(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (chat, here) = (&rig.chat, rig.here);
    let post = |channel: i64| {
        let count = || {
            (rig.cx).read(|cx| {
                rig.models
                    .read(cx)
                    .activity
                    .read(cx)
                    .unread(here, ch(channel))
            })
        };
        let (id, before) = (rig.on_server(|s| s.post(channel, 2, "new")), count());
        let news = json!({"channel_id": channel, "message_id": id, "author_id": 2,
            "mentions_you": false, "mentions_everyone": false});
        let news = json!({"channels": [news]});
        rig.server.broadcast("channel_activity", news);
        rig.wait("an unread message", || count() != before);
        id
    };
    let (seen, newest) = (post(1), post(1));
    let elsewhere = post(2);
    rig.sends(
        "mark_read",
        &json!({"channel_id": 1, "message_id": seen}),
        |cx| chat.mark_seen(here, ch(1), msg(seen), cx),
    );
    rig.sends(
        "mark_read",
        &json!({"channel_id": 2, "message_id": elsewhere}),
        |cx| chat.mark_read(here, vec![ch(2)], cx),
    );
    rig.sends(
        "mark_read",
        &json!({"channel_id": 1, "message_id": newest}),
        |cx| chat.mark_server_read(here, cx),
    );
    rig.sends("ping", &json!({}), |cx| chat.retry_now(here, cx));
}
