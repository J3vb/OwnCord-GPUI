//! The thread menu, followed threads and the thread panel.

use super::*;

pub(super) fn moderate(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    on: bool,
) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    let channels = fixtures::channels()
        .iter()
        .map(|c| {
            let mut c = (**c).clone();
            c.can_delete_others = Some(on);
            Arc::new(c)
        })
        .collect();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(rev),
                    vec![DeltaKind::ChannelTreeChanged { channels }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
}

/// The thread's menu holds what the viewer may do: nothing for a reader,
/// rename and archive for its starter while it is not locked, lock and
/// delete too for a moderator. Rename keeps a refused name with the reason;
/// delete asks first.
#[gpui::test]
fn the_thread_menu_changes_the_thread_as_far_as_the_viewer_may(cx: &mut TestAppContext) {
    use feat_chat::ThreadPanel;
    use owncord_client::types::{ActionOutcome, ThreadAction, WsErrorCode};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let me = vcx.read_entity(&models, |m, cx| m.servers.read(cx).user(session()));
    moderate(&models, &mut vcx, 2, false);
    thread_delta(&models, &mut vcx, 3, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    let panel = vcx.read_entity(&shell, |s, _| s.thread_panel().clone());
    let labels = |vcx: &mut VisualTestContext| -> Vec<String> {
        vcx.update(|_, cx| {
            ThreadPanel::menu(&panel, cx)
                .iter()
                .filter(|i| !i.is_separator())
                .map(|i| i.label().to_owned())
                .collect()
        })
    };
    assert!(labels(&mut vcx).is_empty(), "a reader");
    assert!(vcx.debug_bounds("thread-more").is_none());

    let mut own = map_vote(true);
    own.owner = me;
    thread_delta(&models, &mut vcx, 4, vec![own.clone()]);
    assert_eq!(
        labels(&mut vcx),
        ["Rename thread", "Hide after inactivity", "Archive thread"]
    );
    own.locked = true;
    thread_delta(&models, &mut vcx, 5, vec![own.clone()]);
    assert!(labels(&mut vcx).is_empty(), "locked is the moderators'");
    assert!(vcx.debug_bounds("thread-locked").is_some());

    moderate(&models, &mut vcx, 6, true);
    assert!(vcx.debug_bounds("thread-locked").is_none());
    assert_eq!(
        labels(&mut vcx),
        [
            "Rename thread",
            "Hide after inactivity",
            "Archive thread",
            "Unlock thread",
            "Delete thread"
        ]
    );
    let menu = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ThreadPanel::menu(&panel, cx));
    let items = menu(&mut vcx);
    pick(&mut vcx, &items, "Unlock thread");
    assert!(matches!(
        sent.thread_actions.borrow().last(),
        Some(ThreadAction::Update {
            locked: Some(false),
            archived: None,
            name: None,
            ..
        })
    ));

    sent.thread_outcome
        .set(Some(ActionOutcome::Refused(Some(WsErrorCode::Forbidden))));
    pick(&mut vcx, &items, "Rename thread");
    vcx.simulate_input("!");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("rename-thread-error").is_some());
    sent.thread_outcome.set(None);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("rename-thread").is_none());
    assert!(matches!(
        sent.thread_actions.borrow().last(),
        Some(ThreadAction::Update { name: Some(name), .. }) if name == "Map vote!"
    ));

    let before = sent.thread_actions.borrow().len();
    pick(&mut vcx, &items, "Delete thread");
    assert_eq!(sent.thread_actions.borrow().len(), before, "asks first");
}

/// "Hide after inactivity" in the thread's menu marks the time it has now and sets
/// another; who may not change the thread does not see it (UI-75).
#[gpui::test]
fn the_thread_menu_sets_the_hide_time(cx: &mut TestAppContext) {
    use feat_chat::ThreadPanel;
    use owncord_client::types::ThreadAction;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    moderate(&models, &mut vcx, 2, true);
    thread_delta(&models, &mut vcx, 3, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    let panel = vcx.read_entity(&shell, |s, _| s.thread_panel().clone());
    let times = |vcx: &mut VisualTestContext| {
        let menu = vcx.update(|_, cx| ThreadPanel::menu(&panel, cx));
        let item = menu
            .into_iter()
            .find(|i| i.label() == "Hide after inactivity");
        item.map(|i| i.items().to_vec()).unwrap_or_default()
    };
    let items = times(&mut vcx);
    let labels: Vec<&str> = items.iter().map(|i| i.label()).collect();
    assert_eq!(labels, ["1 hour", "24 hours", "3 days", "1 week"]);
    let picked = |items: &[owncord_ui::kit::MenuItem]| -> Vec<bool> {
        items.iter().map(|i| i.is_picked()).collect()
    };
    assert_eq!(picked(&items), [false, true, false, false]);
    pick(&mut vcx, &items, "1 week");
    assert!(matches!(
        sent.thread_actions.borrow().last(),
        Some(ThreadAction::Update {
            auto_archive_minutes: Some(10080),
            name: None,
            archived: None,
            locked: None,
            ..
        })
    ));
    let mut week = map_vote(true);
    week.auto_archive_minutes = 10080;
    thread_delta(&models, &mut vcx, 4, vec![week]);
    assert_eq!(picked(&times(&mut vcx)), [false, false, false, true]);
    moderate(&models, &mut vcx, 5, false);
    assert!(times(&mut vcx).is_empty(), "a reader");
}

/// The thread's pin button drops its pinned messages over the thread, which
/// stays open: Escape or a press beside them closes only the list, a jump
/// closes it and goes to the message, Unpin asks for the thread's message.
/// Another thread starts with the list closed (UI-76).
#[gpui::test]
fn a_threads_pins_drop_down_over_it(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut row = (*pinned(3)).clone();
    row.channel = ch(50);
    *sent.pins.borrow_mut() = vec![Arc::new(row)];
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    assert!(vcx.debug_bounds("thread-pins").is_none());

    click(&mut vcx, "thread-pins-button");
    let (panel, list) = (
        bounds(&mut vcx, "thread-panel"),
        bounds(&mut vcx, "thread-pins"),
    );
    assert!(
        list.left() >= panel.left() && list.right() <= panel.right(),
        "{list:?} in {panel:?}"
    );
    assert_eq!(sent.pin_reads.get(), 1, "read once");
    assert!(vcx.debug_bounds("pins-panel").is_none());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("thread-pins").is_none());
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));

    click(&mut vcx, "thread-pins-button");
    click(&mut vcx, "pin-unpin-0");
    assert_eq!(
        *sent.actions.borrow(),
        [(ch(50), row_id(3), MessageAction::Pin { pinned: false })]
    );
    assert!(
        vcx.debug_bounds("pin-card-0").is_some(),
        "until the server says"
    );
    sent.pins.borrow_mut().clear();
    pins_changed(&models, &mut vcx, 50, 3);
    assert!(vcx.debug_bounds("pins-empty").is_some());
    let cover = bounds(&mut vcx, "thread-pins-cover");
    vcx.simulate_click(
        gpui::point(cover.center().x, cover.bottom() - px(8.)),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("thread-pins").is_none());

    let mut row = (*pinned(4)).clone();
    row.channel = ch(50);
    *sent.pins.borrow_mut() = vec![Arc::new(row)];
    click(&mut vcx, "thread-pins-button");
    click(&mut vcx, "pin-jump-0");
    assert_eq!(jumps(&sent), [(ch(50), row_id(4))]);
    assert!(vcx.debug_bounds("thread-pins").is_none());
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));

    click(&mut vcx, "thread-pins-button");
    click(&mut vcx, "thread-close");
    click(&mut vcx, "thread-chip-3");
    assert!(vcx.debug_bounds("thread-pins").is_none(), "closed with it");
}

/// The hand beside the picker's search field sets the skin tone: picks,
/// typed shortcodes and the `:` list use it, emoji without tones stay as
/// they are, and Escape closes the list before the picker (UI-77).
#[gpui::test]
fn the_skin_tone_applies_to_every_way_to_pick(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set_emoji(&models, &mut vcx, 2, &[]);
    click(&mut vcx, "emoji-button");
    click(&mut vcx, "skin-tone-button");
    assert!(vcx.debug_bounds("skin-tones").is_some());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("skin-tones").is_none());
    assert!(vcx.debug_bounds("emoji-picker").is_some());

    click(&mut vcx, "skin-tone-button");
    click(&mut vcx, "skin-tone-3");
    assert!(vcx.debug_bounds("skin-tones").is_none());
    vcx.simulate_input("thumbsup");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "\u{1F44D}\u{1F3FD}");

    vcx.simulate_input(" :thumbsup");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input(":eyes: :thumbsup:");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let text = sent.sends.borrow().last().map(|s| s.2.clone());
    assert_eq!(
        text.as_deref(),
        Some("\u{1F44D}\u{1F3FD} \u{1F44D}\u{1F3FD} \u{1F440} \u{1F44D}\u{1F3FD}")
    );
}

/// The threads the viewer follows stand under their channel, the newest
/// reply first: five, then "N more" which unfolds the rest. A click opens
/// one beside its channel; its menu marks it as read and unfollows it.
/// Threads not followed or archived have no row (UI-78).
#[gpui::test]
fn followed_threads_stand_under_their_channel(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, ThreadAction, UnreadRow};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut threads: Vec<_> = (0..7_i64)
        .map(|n| {
            let mut t = map_vote(true);
            t.id = ch(50 + n);
            t.name = Arc::from(format!("Thread {n}"));
            t.last_message_at = Some(Arc::from(format!("2026-12-19T1{n}:00:00Z")));
            t
        })
        .collect();
    let (mut other, mut old) = (map_vote(false), map_vote(true));
    (other.id, old.id, old.archived) = (ch(60), ch(61), true);
    threads.extend([other, old]);
    thread_delta(&models, &mut vcx, 2, threads.clone());

    let (newest, fifth) = (
        bounds(&mut vcx, "followed-thread-56"),
        bounds(&mut vcx, "followed-thread-52"),
    );
    let channel = bounds(&mut vcx, "sidebar");
    assert!(newest.top() < fifth.top(), "{newest:?} {fifth:?}");
    assert!(newest.right() <= channel.right());
    for hidden in [
        "followed-thread-51",
        "followed-thread-60",
        "followed-thread-61",
    ] {
        assert!(vcx.debug_bounds(hidden).is_none(), "{hidden}");
    }
    click(&mut vcx, "more-threads-1");
    assert!(vcx.debug_bounds("followed-thread-50").is_some());
    click(&mut vcx, "more-threads-1");
    assert!(vcx.debug_bounds("followed-thread-50").is_none());

    vcx.simulate_keystrokes("alt-down");
    vcx.run_until_parked();
    assert_ne!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));
    click(&mut vcx, "followed-thread-56");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(56)));

    let mut unread = UnreadRow::default();
    unread.unread = 3;
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let kinds = vec![DeltaKind::UnreadChanged {
                channel: ch(55),
                unread,
            }];
            m.apply_group(DeltaGroup::new(session(), Rev(3), kinds), cx);
        });
    });
    vcx.run_until_parked();
    let menu = vcx.read_entity(&shell, |s, cx| s.followed_menu(ch(55), cx));
    let labels: Vec<&str> = menu.iter().map(|i| i.label()).collect();
    assert_eq!(labels, ["Mark as Read", "Unfollow Thread"]);
    pick(&mut vcx, &menu, "Mark as Read");
    assert_eq!(sent.marks_read.borrow().last(), Some(&vec![ch(55)]));
    pick(&mut vcx, &menu, "Unfollow Thread");
    assert!(matches!(
        sent.thread_actions.borrow().last(),
        Some(ThreadAction::Follow { thread, follow: false }) if *thread == ch(55)
    ));
    let read = vcx.read_entity(&shell, |s, cx| s.followed_menu(ch(56), cx));
    assert!(!read[0].is_enabled(), "nothing to read");
    for t in &mut threads {
        t.following = Some(false);
    }
    thread_delta(&models, &mut vcx, 4, threads);
    assert!(vcx.debug_bounds("followed-thread-56").is_none());
}

/// Channel numbers repeat from server to server: the threads unfolded under
/// a channel of one stay folded under the same number of another.
#[gpui::test]
fn unfolded_threads_belong_to_their_server(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    let (_shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let threads: Vec<_> = (0..7_i64)
        .map(|n| {
            let mut t = map_vote(true);
            t.id = ch(50 + n);
            t.last_message_at = Some(Arc::from(format!("2026-12-19T1{n}:00:00Z")));
            t
        })
        .collect();
    thread_delta(&models, &mut vcx, 2, threads.clone());
    click(&mut vcx, "more-threads-1");
    assert!(vcx.debug_bounds("followed-thread-50").is_some());

    let other = SessionId::new(2).unwrap();
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, _| s.signed_in("work:8443", "Work", other));
        models.update(cx, |m, cx| {
            let kinds = vec![
                DeltaKind::ChannelTreeChanged {
                    channels: fixtures::channels().to_vec().into(),
                },
                DeltaKind::ThreadsChanged {
                    threads: threads.into_iter().map(Arc::new).collect(),
                },
            ];
            m.apply_group(DeltaGroup::new(other, Rev(1), kinds), cx);
        });
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_server(other);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("followed-thread-56").is_some());
    assert!(vcx.debug_bounds("followed-thread-50").is_none());
}

/// An archived thread says that sending reopens it; a starter that was
/// deleted says so in its place.
#[gpui::test]
fn the_thread_panel_says_archived_and_deleted_starter(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    assert!(vcx.debug_bounds("thread-archived-note").is_none());
    assert!(vcx.debug_bounds("thread-starter-deleted").is_none());
    let mut old = map_vote(true);
    (old.archived, old.starter) = (true, None);
    thread_delta(&models, &mut vcx, 3, vec![old]);
    assert!(vcx.debug_bounds("thread-archived-note").is_some());
    assert!(vcx.debug_bounds("thread-starter-deleted").is_some());
    assert!(vcx.debug_bounds("thread-starter").is_none());
}

/// Reply, the lists and edit in place work in the thread's own message box.
/// Closing the thread drops them and keeps picked mentions with its draft;
/// a thread closed to the viewer offers none of it.
#[gpui::test]
fn the_thread_replies_completes_and_edits_in_place(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, MessageKey, Rev};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    let me = vcx.read_entity(&models, |m, cx| m.servers.read(cx).user(session()));
    let row = |own: bool, n: i64| {
        let rows = fixtures::messages(50, 12);
        let row = rows.iter().find(|r| (Some(r.author) == me) == own).unwrap();
        let mut row = (**row).clone();
        row.key = MessageKey::Server(owncord_client::types::MessageId::new(n).unwrap());
        Arc::new(row)
    };
    let (theirs, mine) = (row(false, 901), row(true, 902));
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(3),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(50)),
                        rows: vec![Arc::clone(&theirs), Arc::clone(&mine)],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let gates = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| {
            let (a, b) = (s.affordances_for(&theirs, cx), s.affordances_for(&mine, cx));
            (a.reply, a.react, b.edit)
        })
    };
    assert_eq!(gates(&mut vcx), (true, true, true));

    let panel = bounds(&mut vcx, "thread-panel");
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_reply(&theirs, window, cx)));
    vcx.simulate_input("hey @fo");
    vcx.run_until_parked();
    for part in ["reply-bar", "autocomplete-0"] {
        let b = bounds(&mut vcx, part);
        assert!(panel.contains(&b.center()), "{part}: {b:?} in {panel:?}");
    }
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("you");
    // Another pane's Escape order: the reply goes, then the thread.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("reply-bar").is_none());
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(thread_shown(&shell, &mut vcx), None);

    click(&mut vcx, "thread-chip-3");
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_reply(&theirs, window, cx)));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let last = sent.replies.borrow().last().cloned().unwrap();
    assert_eq!(last.1, "hey <@2> you", "the pick came back with the draft");
    assert_eq!(Some(last.2.id), theirs.server_id());

    vcx.simulate_keystrokes("up");
    vcx.run_until_parked();
    let field = bounds(&mut vcx, "edit-field");
    assert!(panel.contains(&field.center()), "{field:?} in {panel:?}");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("edit-field").is_none());
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));

    moderate(&models, &mut vcx, 4, false);
    let mut locked = map_vote(true);
    locked.locked = true;
    thread_delta(&models, &mut vcx, 5, vec![locked]);
    assert_eq!(gates(&mut vcx), (false, false, false), "locked");
}

/// A message in a thread follows the parent channel's verdicts: Pin and
/// Delete of another's message as the parent allows them, never the rules
/// of a DM. Edit goes where the viewer may not post.
#[gpui::test]
fn thread_messages_follow_the_parent_channels_rules(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(false)]);
    let theirs = |vcx: &mut VisualTestContext, channel: i64| {
        let me = vcx.update(|_, cx| models.read(cx).servers.read(cx).user(session()));
        let rows = fixtures::messages(channel, 12);
        let row = rows.iter().find(|r| Some(r.author) != me).unwrap();
        vcx.read_entity(&shell, |s, cx| s.affordances_for(row, cx))
    };
    let set = |vcx: &mut VisualTestContext, rev: u64, pin: bool, delete: bool| {
        let channels = fixtures::channels()
            .iter()
            .map(|c| {
                let mut c = (**c).clone();
                (c.can_pin, c.can_delete_others) = (Some(pin), Some(delete));
                c.can_send = Some(false);
                Arc::new(c)
            })
            .collect();
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(
                    DeltaGroup::new(
                        session(),
                        Rev(rev),
                        vec![DeltaKind::ChannelTreeChanged { channels }],
                    ),
                    cx,
                );
            });
        });
        vcx.run_until_parked();
    };
    set(&mut vcx, 3, false, true);
    let moderator = theirs(&mut vcx, 50);
    assert!(moderator.delete && !moderator.pin);
    set(&mut vcx, 4, false, false);
    let member = theirs(&mut vcx, 50);
    assert!(!member.delete && !member.pin && !member.create_thread);
    // A thread this client does not know offers no moderation either.
    let unknown = theirs(&mut vcx, 51);
    assert!(!unknown.delete && !unknown.pin);

    let own = vcx.update(|_, cx| {
        let me = models.read(cx).servers.read(cx).user(session());
        let rows = fixtures::messages(fixtures::GENERAL, 12);
        rows.iter().find(|r| Some(r.author) == me).cloned().unwrap()
    });
    let own = vcx.read_entity(&shell, |s, cx| s.affordances_for(&own, cx));
    assert!(!own.edit && own.delete, "no edit where posting is refused");
}

/// `rows` are all of thread 50.
pub(super) fn replies(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    rows: &Arc<[Arc<owncord_client::types::MessageRow>]>,
) {
    use owncord_client::types::{DeltaGroup, DeltaKind, HistoryEdge, Rev};
    let window = WindowKey(ch(50));
    let kinds = vec![
        DeltaKind::WindowSnapshot {
            window,
            rev: Rev(rev),
            rows: Arc::clone(rows),
            stale: false,
        },
        DeltaKind::HistoryChanged {
            window,
            older: HistoryEdge::End,
            newer: HistoryEdge::End,
        },
    ];
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(rev), kinds), cx);
        });
    });
    vcx.run_until_parked();
}

/// A thread shows where its new replies begin and leads back to the newest
/// one, as a channel does. Mark Unread is offered where the viewer follows
/// the thread: only there anything counts.
#[gpui::test]
fn a_thread_shows_what_is_new_in_it(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, UnreadRow};
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    let rows = fixtures::messages(50, 40);
    let mut unread = UnreadRow::default();
    (unread.unread, unread.last_read) = (30, rows[9].server_id());
    let kinds = vec![DeltaKind::UnreadChanged {
        channel: ch(50),
        unread,
    }];
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(3), kinds), cx);
        });
    });
    click(&mut vcx, "thread-chip-3");
    replies(&models, &mut vcx, 4, &rows);
    let panel = bounds(&mut vcx, "thread-panel");
    for part in ["unread-bar", "to-newest"] {
        let b = bounds(&mut vcx, part);
        assert!(panel.contains(&b.center()), "{part}: {b:?} in {panel:?}");
    }
    let read = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&models, |m, cx| {
            m.navigator.read(cx).visible_panes().thread_at_bottom
        })
    };
    assert!(!read(&mut vcx), "the newest reply is not in view");
    click(&mut vcx, "to-newest");
    vcx.run_until_parked();
    assert!(read(&mut vcx));
    assert!(vcx.debug_bounds("unread-bar").is_none());

    let marks = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| s.affordances_for(&rows[20], cx).mark_unread)
    };
    assert!(marks(&mut vcx));
    thread_delta(&models, &mut vcx, 5, vec![map_vote(false)]);
    assert!(!marks(&mut vcx));
}

/// Edge case: the window that renames is closed before the answer comes.
#[gpui::test]
fn a_closed_rename_still_tells_what_went_wrong(cx: &mut TestAppContext) {
    use feat_chat::ThreadPanel;
    use owncord_client::types::{ActionOutcome, WsErrorCode};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    moderate(&models, &mut vcx, 2, true);
    thread_delta(&models, &mut vcx, 3, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    let panel = vcx.read_entity(&shell, |s, _| s.thread_panel().clone());
    sent.action_wait.set(Duration::from_secs(1));
    for (outcome, told) in [
        (None, &[][..]),
        (
            Some(ActionOutcome::Refused(Some(WsErrorCode::BadRequest))),
            &["Check the thread name, then try again"],
        ),
    ] {
        sent.thread_outcome.set(outcome);
        let items = vcx.update(|_, cx| ThreadPanel::menu(&panel, cx));
        pick(&mut vcx, &items, "Rename thread");
        vcx.simulate_input("!");
        vcx.simulate_keystrokes("enter");
        vcx.simulate_keystrokes("escape");
        assert!(vcx.debug_bounds("rename-thread").is_none());
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
        assert_eq!(toast_texts(&mut vcx), told);
    }
}
