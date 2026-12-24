//! When the sidebar, the member list and the messages are drawn again
//! (D-565): for each change, those of the three that show it and no others.

use owncord_client::PeerSound;
use owncord_client::types::{
    CallStatus, DeltaGroup, DeltaKind, MemberRow, PresenceRow, ReplyRef, ReplySnippet, Rev,
    UnreadRow, UserId, UserStatus,
};

use super::*;

const NONE: [bool; 3] = [false; 3];
const SIDEBAR: [bool; 3] = [true, false, false];
const MEMBERS: [bool; 3] = [false, true, false];
const MESSAGES: [bool; 3] = [false, false, true];

struct Parts {
    shell: Entity<ServerShell>,
    sent: Rc<Sent>,
    models: Entity<ViewModels>,
    vcx: VisualTestContext,
}

impl Parts {
    /// The shell once it stands still, with everybody it lists.
    fn open(cx: &mut TestAppContext) -> Self {
        let (shell, sent, vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
        let mut parts = Self {
            shell,
            sent,
            models,
            vcx,
        };
        // The first key after the mouse draws the window for the focus ring,
        // and each part takes its first look at the shell.
        parts.vcx.simulate_input("h");
        parts.changed(|p| p.shell(|_, _, cx| cx.notify()));
        parts
    }

    /// Which of the sidebar, the member list and the messages `act` had
    /// drawn again.
    fn changed(&mut self, act: impl FnOnce(&mut Self)) -> [bool; 3] {
        let draws = |p: &Self| p.vcx.read(|cx| p.shell.read(cx).draws(cx));
        self.vcx.run_until_parked();
        let before = draws(self);
        act(self);
        self.vcx.run_until_parked();
        let now = draws(self);
        std::array::from_fn(|i| now[i] != before[i])
    }

    /// Whether `act` had the results of the search drawn again.
    fn searched(&mut self, act: impl FnOnce(&mut Self)) -> bool {
        let draws = |p: &Self| p.vcx.read(|cx| p.shell.read(cx).search_draws(cx));
        self.vcx.run_until_parked();
        let before = draws(self);
        act(self);
        self.vcx.run_until_parked();
        draws(self) != before
    }

    /// Whether `act` had the messages of the thread and those of the DM
    /// popup drawn again.
    fn beside(&mut self, act: impl FnOnce(&mut Self)) -> [bool; 2] {
        let draws = |p: &Self| {
            p.vcx.read(|cx| {
                let shell = p.shell.read(cx);
                let thread = shell.thread_panel().read(cx).list();
                let popup = shell.dock().read(cx).popup_list();
                [thread, popup].map(|l| l.map_or(0, |l| l.read(cx).draws()))
            })
        };
        self.vcx.run_until_parked();
        let before = draws(self);
        act(self);
        self.vcx.run_until_parked();
        let now = draws(self);
        [now[0] != before[0], now[1] != before[1]]
    }

    fn apply(&mut self, session: SessionId, kind: DeltaKind) {
        self.models.update(&mut self.vcx, |m, cx| {
            m.apply_group(DeltaGroup::new(session, Rev(90), vec![kind]), cx);
        });
    }

    fn models(&mut self, change: impl FnOnce(&Entity<ViewModels>, &mut App)) {
        let models = self.models.clone();
        self.vcx.update(|_, cx| change(&models, cx));
    }

    fn shell(
        &mut self,
        change: impl FnOnce(&mut ServerShell, &mut gpui::Window, &mut gpui::Context<ServerShell>),
    ) {
        self.shell
            .update_in(&mut self.vcx, |s, window, cx| change(s, window, cx));
    }
}

fn person(user: i64, name: &str, display: &str) -> DeltaKind {
    let row = MemberRow::new(UserId::new(user).unwrap(), name).with_display_name(Some(display));
    DeltaKind::MemberChanged { row: Arc::new(row) }
}

fn counters(unread: u32, last_read: usize) -> UnreadRow {
    let mut row = UnreadRow::default();
    row.unread = unread;
    row.last_read = Some(row_id(last_read));
    row
}

/// Typing, a read pointer that moves with each message, and what happens on
/// a server that is not on screen.
#[gpui::test]
fn what_others_do_elsewhere_draws_none(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    let typing = p.changed(|p| p.models(|m, cx| fixtures::set_typing(m, session(), 1, &[2], cx)));
    assert_eq!(typing, NONE, "typing");

    let read = |unread, at| DeltaKind::UnreadChanged {
        channel: ch(fixtures::GENERAL),
        unread: counters(unread, at),
    };
    p.apply(session(), read(0, 9));
    assert_eq!(p.changed(|p| p.apply(session(), read(0, 10))), NONE, "read");

    let other = SessionId::new(101).unwrap();
    p.models(|m, cx| {
        let servers = m.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.signed_in("club:8443", "Book club", other);
            cx.notify();
        });
    });
    let unread = p.changed(|p| p.models(|m, cx| fixtures::set_unread(m, other, 1, 3, 1, cx)));
    assert_eq!(unread, NONE, "unread on another server");

    let dms = |text| vec![fixtures::dm(70, "badger", 3, text)];
    p.models(|m, cx| fixtures::set_dms(m, session(), dms("hi"), cx));
    let message = p.changed(|p| {
        p.models(|m, cx| fixtures::set_dms(m, session(), dms("are you there?"), cx));
    });
    assert_eq!(message, NONE, "a message in a DM");
}

/// What the shell draws beside them: the list under the composer, the
/// search field and its list, and the pointer over a bar.
#[gpui::test]
fn what_the_user_does_beside_them_draws_none(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    let list = p.changed(|p| {
        p.vcx.simulate_input(" @");
        p.vcx.run_until_parked();
        p.vcx.simulate_keystrokes("down");
        p.vcx.simulate_input("h");
        p.vcx.run_until_parked();
        let shown = rows(&p.shell, &mut p.vcx);
        assert_eq!(shown, Some(vec!["@heron".into()]));
    });
    assert_eq!(list, NONE, "the suggestions");

    // The first move after a key draws the window for the focus ring.
    hover(&mut p.vcx, "search");
    let hover = p.changed(|p| {
        hover(&mut p.vcx, "server-tab-0");
        hover(&mut p.vcx, "search");
    });
    assert_eq!(hover, NONE, "the pointer over the bars");

    p.vcx.simulate_keystrokes("ctrl-k");
    let search = p.changed(|p| p.vcx.simulate_input("ga"));
    assert_eq!(search, NONE, "the search field");
}

/// Each of them hears of what it shows.
#[gpui::test]
fn what_they_show_draws_the_ones_that_show_it(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    let unread = p.changed(|p| p.models(|m, cx| fixtures::set_unread(m, session(), 2, 3, 1, cx)));
    assert_eq!(unread, SIDEBAR, "unread");

    // Heron talks in Lounge.
    let name = p.changed(|p| p.apply(session(), person(3, "heron", "Grey heron")));
    assert_eq!(name, [true; 3], "a name");

    let (fox, volume) = (UserId::new(2).unwrap(), PeerSound::DEFAULT.volume);
    let hushed = p.changed(|p| {
        let sound = PeerSound {
            volume,
            muted: true,
        };
        p.sent.peer_sounds.borrow_mut().insert(fox, sound);
        p.shell(|_, _, cx| cx.notify());
    });
    assert_eq!(hushed, SIDEBAR, "somebody turned off for the viewer");

    let threads = p.changed(|p| thread_delta(&p.models, &mut p.vcx, 91, vec![map_vote(true)]));
    assert_eq!(threads, [true, false, true], "a thread");
}

/// A reply in a thread shows under the message the thread began with, and
/// only there; the sidebar has the names of those the viewer follows.
#[gpui::test]
fn a_reply_in_a_thread_draws_the_messages_of_its_channel(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    let threads = |here: u32, elsewhere: u32| {
        let (mut a, mut b) = (map_vote(true), map_vote(true));
        a.message_count = here;
        (b.id, b.parent, b.starter) = (ch(51), ch(2), None);
        b.message_count = elsewhere;
        b.last_message_at = Some(format!("2026-12-20T10:00:{elsewhere:02}Z").into());
        DeltaKind::ThreadsChanged {
            threads: [a, b].map(Arc::new).into(),
        }
    };
    thread_delta(&p.models, &mut p.vcx, 91, vec![map_vote(true)]);
    p.apply(session(), threads(12, 1));
    let elsewhere = p.changed(|p| p.apply(session(), threads(12, 2)));
    assert_eq!(elsewhere, NONE, "in another channel");
    let here = p.changed(|p| p.apply(session(), threads(13, 2)));
    assert_eq!(here, MESSAGES, "in the open one");
}

/// A drag over a text draws the list the text stands in, at each move.
#[gpui::test]
fn selecting_text_draws_the_messages(cx: &mut TestAppContext) {
    let (left, none) = (gpui::MouseButton::Left, Modifiers::default());
    let mut p = Parts::open(cx);
    let [first, last] = ["message-body-9", "message-body-10"].map(|m| bounds(&mut p.vcx, m));
    let from = gpui::point(first.left() + px(1.), first.center().y);
    let to = gpui::point(last.right() - px(2.), last.center().y);
    p.vcx.simulate_mouse_move(from, None, none);
    p.vcx.simulate_mouse_down(from, left, none);
    for x in [px(-20.), px(0.)] {
        let to = gpui::point(to.x + x, to.y);
        let drag = p.changed(|p| p.vcx.simulate_mouse_move(to, left, none));
        assert_eq!(drag, MESSAGES);
    }
    p.vcx.simulate_mouse_up(to, left, none);
    p.vcx.simulate_keystrokes("ctrl-c");
    let copied = p.vcx.update(|_, cx| cx.read_from_clipboard());
    let copied = copied.and_then(|c| c.text()).unwrap_or_default();
    assert_eq!(copied.lines().count(), 2, "{copied}");
}

/// What the user does with a message, in the shell's keeping.
#[gpui::test]
fn what_is_done_to_a_message_draws_the_messages(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    let row = Arc::clone(&fixtures::messages(fixtures::GENERAL, 12)[10]);
    let reply = p.changed(|p| p.shell(|s, window, cx| s.start_reply(&row, window, cx)));
    assert_eq!(reply, MESSAGES, "a reply begins");
    let dropped = p.changed(|p| p.vcx.simulate_keystrokes("escape"));
    assert_eq!(dropped, MESSAGES, "and is dropped");
}

/// The member list's own search.
#[gpui::test]
fn the_member_search_draws_the_member_list(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    click(&mut p.vcx, "member-search-open");
    p.vcx.simulate_input("H");
    let typed = p.changed(|p| p.vcx.simulate_input("ER"));
    assert_eq!(typed, MEMBERS);
    let ids = ["member-2", "member-3"].map(|m| p.vcx.debug_bounds(m).is_some());
    assert_eq!(ids, [false, true]);
}

/// "last 5m ago" on the chip of a thread goes on where nothing else happens.
#[gpui::test]
fn the_time_on_a_thread_chip_moves_on(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    let after = |p: &mut Parts, rev, ago: i64| {
        let at = owncord_viewmodel::now_unix() - ago;
        let at = owncord_viewmodel::local_time(at, &owncord_viewmodel::TimeZone::UTC).unwrap();
        let mut thread = map_vote(true);
        thread.last_message_at = Some(format!("{at}Z").into());
        thread_delta(&p.models, &mut p.vcx, rev, vec![thread]);
        p.changed(|p| {
            p.vcx.executor().advance_clock(Duration::from_secs(20));
        })
    };
    assert_eq!(after(&mut p, 91, 3 * 86_400), NONE, "days ago");
    assert_eq!(after(&mut p, 92, 5 * 60), MESSAGES, "minutes ago");
}

/// The viewer's timeout ends by itself: the voice channels can be joined again,
/// the messages take reactions and the member list offers "Join".
#[expect(
    clippy::disallowed_methods,
    reason = "a timeout ends on the real clock"
)]
#[gpui::test]
fn the_end_of_a_timeout_draws_what_was_off(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    let lasts = Duration::from_millis(1_500);
    let until = owncord_viewmodel::now_unix_ms() + 1_500;
    posting(&p.models, &mut p.vcx, 91, (false, false), Some(until));
    let over = p.changed(|p| {
        std::thread::sleep(lasts);
        p.vcx.executor().advance_clock(lasts);
    });
    assert_eq!(over, [true, true, true]);
}

/// Who speaks in the call of the sample user.
fn speak(models: &Entity<ViewModels>, users: &[i64], cx: &mut App) {
    let mut status = models.read(cx).voice.read(cx).status().clone();
    let CallStatus::Held { media, .. } = &mut status else {
        panic!("no call");
    };
    media.speaking = (users.iter()).filter_map(|u| UserId::new(*u)).collect();
    let now = std::time::Instant::now();
    models.update(cx, |m, cx| m.set_call_status(status, now, cx));
}

/// Who speaks changes several times a second and shows in the sidebar only.
/// The ping comes every two seconds: it stands in the voice panel there and
/// in Room Info under the members.
#[gpui::test]
fn a_call_leaves_the_messages_alone(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    let start = std::time::Duration::from_millis(100);
    let joined = p.changed(|p| p.models(|m, cx| fixtures::call(m, session(), start, cx)));
    assert_eq!(joined, [true; 3], "the button of a call's row follows it");
    let speaking = p.changed(|p| p.models(|m, cx| speak(m, &[2, 3], cx)));
    assert_eq!(speaking, SIDEBAR);
    let measured = p.changed(|p| p.models(|m, cx| fixtures::measure(m, &[40, 90, 220], cx)));
    assert_eq!(measured, [true, true, false]);

    // Nothing of what the client only keeps for its connection card shows.
    let kept = p.changed(|p| {
        p.models(|m, cx| {
            let mut status = m.read(cx).voice.read(cx).status().clone();
            if let CallStatus::Held { media, .. } = &mut status {
                media.sent.total_bytes += 4_000;
            }
            let now = std::time::Instant::now();
            m.update(cx, |m, cx| m.set_call_status(status, now, cx));
        });
    });
    assert_eq!(kept, NONE);
}

/// Who is online shows in the member list, and as a number in the sidebar.
#[gpui::test]
fn presence_draws_the_member_list(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    let presence = |status| DeltaKind::PresenceChanged {
        user: UserId::new(4).unwrap(),
        presence: Arc::new(PresenceRow::new(status)),
    };
    let idle = p.changed(|p| p.apply(session(), presence(UserStatus::Idle)));
    assert_eq!(idle, MEMBERS);
    let gone = p.changed(|p| p.apply(session(), presence(UserStatus::Offline)));
    assert_eq!(gone, [true, true, false], "one fewer online");
}

fn wheel(vcx: &mut VisualTestContext, over: &'static str) {
    let at = bounds(vcx, over).center();
    vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-60.))),
        ..Default::default()
    });
    vcx.run_until_parked();
}

/// The results of a search are a part of their own: scrolling them draws
/// none of the others, and what happens beside them does not draw them.
#[gpui::test]
fn the_search_results_draw_for_themselves(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    let hits = (1..=30)
        .map(|n| fixtures::search_hit(n, 1, "general", 3, "the harbour map"))
        .collect();
    script(&p.sent, 0, Ok(fixtures::search_page(hits, None)));
    search_for(&mut p.vcx, "harbour");
    let steps = |p: &mut Parts| p.vcx.simulate_keystrokes("down");
    steps(&mut p);
    assert!(p.searched(steps), "a step through them");
    p.vcx.simulate_keystrokes("up up up");
    assert!(
        p.searched(|p| p.vcx.simulate_keystrokes("up")),
        "a step at the first one, which scrolls back to it"
    );
    let name = person(3, "heron", "Grey heron");
    assert!(p.searched(|p| p.apply(session(), name)), "a name in them");
    let typing = |m: &Entity<ViewModels>, cx: &mut App| {
        fixtures::set_typing(m, session(), 1, &[2], cx);
        fixtures::set_unread(m, session(), 2, 3, 1, cx);
    };
    assert!(!p.searched(|p| p.models(typing)), "typing and a count");

    // The first move after a key draws the window for the focus ring.
    hover(&mut p.vcx, "search");
    assert!(!p.searched(|p| hover(&mut p.vcx, "server-tab-0")), "a bar");
    let mut drawn = false;
    let others = p.changed(|p| drawn = p.searched(|p| wheel(&mut p.vcx, "search-body")));
    assert!(drawn, "scrolling them");
    assert_eq!(others, NONE, "scrolling the results");
}

/// "In 40 seconds" counts on in a reply's quote and in a search result, which
/// are drawn for nothing else.
#[gpui::test]
fn a_near_time_counts_on_in_a_quote_and_a_result(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    let text = |ahead: i64| format!("harbour <t:{}:R>", owncord_viewmodel::now_unix() + ahead);
    let second = |p: &mut Parts| p.vcx.executor().advance_clock(Duration::from_secs(1));
    let rows = fixtures::messages(fixtures::GENERAL, 13);
    let mut reply = (*rows[12]).clone();
    reply.reply = Some(Arc::new(ReplyRef {
        id: rows[11].server_id().unwrap(),
        snippet: Some(ReplySnippet::Live {
            author: Some(rows[11].author),
            author_name: Arc::from("badger"),
            byline: owncord_client::types::Byline::Member,
            avatar: None,
            text: Arc::new(owncord_ui::parse_markup(&text(40))),
            has_attachments: false,
        }),
    }));
    assert_eq!(p.changed(second), NONE, "no such time yet");
    p.apply(
        session(),
        DeltaKind::MessagesAppended {
            window: WindowKey(ch(fixtures::GENERAL)),
            rows: vec![Arc::new(reply)],
        },
    );
    assert_eq!(p.changed(second), MESSAGES);

    for (ahead, moves) in [(40, true), (86_400 * 3, false)] {
        let hit = fixtures::search_hit(1, 1, "general", 3, &text(ahead));
        script(&p.sent, 0, Ok(fixtures::search_page(vec![hit], None)));
        search_for(&mut p.vcx, "harbour");
        // The redraw the results before these asked for.
        second(&mut p);
        assert_eq!(p.searched(second), moves, "{ahead} s ahead");
    }
}

/// The messages of a thread beside the chat and of the DM popup follow the
/// same as those of the channel, and what is in their own box.
#[gpui::test]
fn a_thread_and_a_popup_draw_their_messages_only_on_a_change(cx: &mut TestAppContext) {
    let mut p = Parts::open(cx);
    p.models(|m, cx| fixtures::call(m, session(), Duration::ZERO, cx));
    p.models(|m, cx| {
        let dms = vec![fixtures::dm(70, "badger", 3, "hi")];
        fixtures::set_dms(m, session(), dms, cx);
    });
    thread_delta(&p.models, &mut p.vcx, 90, vec![map_vote(true)]);
    click(&mut p.vcx, "thread-chip-3");
    let dm = |p: &mut Parts, change: fn(&mut owncord_viewmodel::Navigator) -> bool| {
        p.models(|m, cx| {
            let navigator = m.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                assert!(change(n));
                cx.notify();
            });
        });
        p.vcx.run_until_parked();
    };
    dm(&mut p, |n| n.open_dm_popup(ch(70)));
    let rows = fixtures::messages(50, 12);
    let said = |channel: i64, n: usize| DeltaKind::MessagesAppended {
        window: WindowKey(ch(channel)),
        rows: vec![Arc::clone(&rows[n])],
    };
    // The first message places a conversation at its end.
    p.apply(session(), said(50, 0));
    p.apply(session(), said(70, 0));
    p.vcx.simulate_input("h");
    p.beside(|p| p.shell(|_, _, cx| cx.notify()));

    let quiet = p.beside(|p| {
        p.vcx.simulate_input("ey");
        p.vcx.run_until_parked();
        p.models(|m, cx| fixtures::set_typing(m, session(), 70, &[3], cx));
        p.vcx.run_until_parked();
        p.models(|m, cx| fixtures::set_unread(m, session(), 2, 3, 1, cx));
    });
    assert_eq!(quiet, [false; 2], "a key, typing, a count");
    let speaking = p.beside(|p| {
        p.models(|m, cx| {
            let tree = m.read(cx).shown_tree().clone();
            tree.update(cx, |_, cx| cx.notify());
        });
    });
    assert_eq!(speaking, [false; 2], "a change of the rooms");

    let name = person(2, "fox", "Fox Cooper");
    assert_eq!(p.beside(|p| p.apply(session(), name)), [true; 2], "a name");
    let thread = p.beside(|p| p.apply(session(), said(50, 1)));
    assert_eq!(thread, [true, false], "a reply in the thread");
    let popup = p.beside(|p| p.apply(session(), said(70, 1)));
    assert_eq!(popup, [false, true], "a message in the DM");

    let row = Arc::clone(&rows[0]);
    let marked = p.beside(|p| p.shell(move |s, w, cx| s.start_reply(&row, w, cx)));
    assert!(marked[0], "the message answered is marked");
    // The popup lies over the button.
    dm(&mut p, |n| n.minimise_dm());
    // The first move after a key draws the window for the focus ring.
    hover(&mut p.vcx, "reply-cancel");
    let left = p.beside(|p| click(&mut p.vcx, "reply-cancel"));
    assert!(p.vcx.debug_bounds("reply-bar").is_none());
    assert!(left[0], "it is not any more");
}
