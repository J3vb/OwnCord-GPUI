//! The view models under GPUI: narrow notifies, barrier handling and
//! the event pump end to end.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AppContext as _, TestAppContext};
use owncord_bridge::{PumpBudget, Wake};
use owncord_client::notify::Level;
use owncord_client::types::{
    Byline, ChannelId, ChannelKind, ChannelRow, DeltaGroup, DeltaKind, DeltaSink as _, MessageId,
    MessageKey, MessageRow, NotificationLevel, Rev, RosterCounts, RowState, ServerPolicies,
    SessionId, SharedAccumulator, UnreadRow, UserId, WindowKey,
};
use owncord_client::types::{
    CallMedia, CallStatus, CallsView, DmRow, EngineState, IncomingCall, JoinAttempt, RequestId,
    VoiceOwner, VoiceRoom, VoiceStateRow,
};
use owncord_viewmodel::{ComeBack, DmCallView, Route, TimeZone, ViewModels, start_pump};

fn sid(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}

fn ch(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

fn channel(id: i64, name: &str) -> Arc<ChannelRow> {
    Arc::new(ChannelRow {
        id: ch(id),
        name: Arc::from(name),
        kind: ChannelKind::Text,
        category_id: None,
        category: None,
        category_position: 0,
        position: id,
        topic: None,
        can_send: None,
        can_attach: None,
        can_bypass_slow_mode: None,
        slow_mode: 0,
        text_chat: None,
        can_delete_others: None,
        can_pin: None,
        can_react: None,
        voice: owncord_client::types::VoiceRules::default(),
        nsfw: false,
        private: false,
        nsfw_acknowledged: false,
        notification_default: NotificationLevel::Unset,
        forum: None,
    })
}

fn msg(id: i64, chan: i64) -> Arc<MessageRow> {
    Arc::new(MessageRow {
        key: MessageKey::Server(MessageId::new(id).unwrap()),
        channel: ch(chan),
        author: UserId::new(7).unwrap(),
        author_name: Arc::from("me"),
        byline: Byline::Member,
        author_avatar: None,
        kind: None,
        content: Arc::from("hello"),
        rich: owncord_client::types::rich_of("hello"),
        timestamp: Arc::from("2026-12-16T18:00:00Z"),
        edited_at: None,
        attachments: Default::default(),
        link_cards: Default::default(),
        client_message_id: None,
        mentions: Default::default(),
        reply: None,
        reactions: Arc::default(),
        pinned: false,
        thread: None,
        group_event: None,
        call: None,
        sticker: None,
        poll: None,
        forward: None,
        state: RowState::Delivered,
    })
}

fn tree(s: SessionId) -> DeltaGroup {
    DeltaGroup::new(
        s,
        Rev(1),
        vec![DeltaKind::ChannelTreeChanged {
            channels: Arc::from(vec![channel(1, "general"), channel(2, "random")]),
        }],
    )
}

#[gpui::test]
fn only_changed_entities_are_notified(cx: &mut TestAppContext) {
    let acked = Rc::new(RefCell::new(Vec::new()));
    let a = Rc::clone(&acked);
    let models = cx.update(|cx| {
        cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(move |s| a.borrow_mut().push(s))))
    });
    let tree_notes = Rc::new(Cell::new(0));
    let win_notes = Rc::new(Cell::new(0));
    let (t, w) = (Rc::clone(&tree_notes), Rc::clone(&win_notes));
    let _subs = cx.update(|cx| {
        let (tree, win) = models.update(cx, |m, cx| {
            (m.shown_tree().clone(), m.window(WindowKey(ch(1)), cx))
        });
        (
            cx.observe(&tree, move |_, _| t.set(t.get() + 1)),
            cx.observe(&win, move |_, _| w.set(w.get() + 1)),
        )
    });

    cx.update(|cx| models.update(cx, |m, cx| m.apply_group(tree(sid(1)), cx)));
    cx.run_until_parked();
    assert_eq!((tree_notes.get(), win_notes.get()), (1, 0));

    // Three appends in one group: the window is notified once, the tree not.
    let group = DeltaGroup::new(
        sid(1),
        Rev(2),
        (1..=3)
            .map(|i| DeltaKind::MessagesAppended {
                window: WindowKey(ch(1)),
                rows: vec![msg(i, 1)],
            })
            .collect(),
    );
    cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    cx.run_until_parked();
    assert_eq!((tree_notes.get(), win_notes.get()), (1, 1));

    // The barrier clears the session, acknowledges it once, and later
    // groups of that session are dropped.
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.navigator.update(cx, |n, _| n.open_channel(sid(1), ch(1)));
            m.apply_group(
                DeltaGroup::new(sid(1), Rev(3), vec![DeltaKind::SessionEnded]),
                cx,
            )
        })
    });
    assert_eq!(*acked.borrow(), vec![sid(1)]);
    cx.update(|cx| models.update(cx, |m, cx| m.apply_group(tree(sid(1)), cx)));
    cx.update(|cx| {
        let m = models.read(cx);
        assert!(m.shown_tree().read(cx).groups().is_empty());
        assert_eq!(m.navigator.read(cx).main(), Route::Connect);
    });
}

/// The open windows show one server: only its custom emoji change what their
/// rows draw.
#[gpui::test]
fn new_emoji_redraw_the_windows_of_their_own_server(cx: &mut TestAppContext) {
    let models =
        cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_: SessionId| {}))));
    show(&models, cx, sid(1));
    let emoji = |session| {
        let kind = DeltaKind::EmojiChanged {
            emoji: Arc::new([]),
        };
        DeltaGroup::new(session, Rev(3), vec![kind])
    };
    let drawn = Rc::new(Cell::new(0));
    let n = Rc::clone(&drawn);
    let _sub = cx.update(|cx| {
        models.update(cx, |m, cx| m.apply_group(tree(sid(1)), cx));
        let win = models.update(cx, |m, cx| m.window(WindowKey(ch(1)), cx));
        cx.observe(&win, move |_, _| n.set(n.get() + 1))
    });
    cx.update(|cx| models.update(cx, |m, cx| m.apply_group(emoji(sid(2)), cx)));
    cx.run_until_parked();
    assert_eq!(drawn.get(), 0, "another server's");
    cx.update(|cx| models.update(cx, |m, cx| m.apply_group(emoji(sid(1)), cx)));
    cx.run_until_parked();
    assert_eq!(drawn.get(), 1);
}

#[gpui::test]
fn the_pump_applies_pushed_groups(cx: &mut TestAppContext) {
    let wake = Arc::new(Wake::new());
    let w = Arc::clone(&wake);
    let acc = Arc::new(SharedAccumulator::new(move || w.wake()));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let _pump = cx.update(|cx| start_pump(&models, Arc::clone(&acc), wake, |_| {}, cx));
    acc.push(tree(sid(2)));
    acc.push(DeltaGroup::new(
        sid(2),
        Rev(2),
        vec![DeltaKind::MessagesAppended {
            window: WindowKey(ch(2)),
            rows: vec![msg(1, 2), msg(2, 2)],
        }],
    ));
    cx.run_until_parked();
    // On a busy computer the first group may spend the turn.
    cx.executor().advance_clock(PumpBudget::default().floor);
    cx.run_until_parked();
    cx.update(|cx| {
        let win = models.update(cx, |m, cx| m.window(WindowKey(ch(2)), cx));
        assert_eq!(win.read(cx).len(), 2);
        assert_eq!(
            models.read(cx).shown_tree().read(cx).text_channels().len(),
            2
        );
    });
}

/// Removing the open channel moves the main pane to the server view; a
/// removed channel that is not open leaves the route alone.
#[gpui::test]
fn a_removed_open_channel_is_left(cx: &mut TestAppContext) {
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let removed = |c: i64| {
        DeltaGroup::new(
            sid(1),
            Rev(2),
            vec![DeltaKind::ChannelRemoved { channel: ch(c) }],
        )
    };
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.apply_group(tree(sid(1)), cx);
            m.navigator.update(cx, |n, _| n.open_channel(sid(1), ch(2)));
            m.apply_group(removed(1), cx);
        });
        let route = models.read(cx).navigator.read(cx).main();
        assert_eq!(
            route,
            Route::Channel {
                session: sid(1),
                channel: ch(2)
            }
        );
        models.update(cx, |m, cx| m.apply_group(removed(2), cx));
        let route = models.read(cx).navigator.read(cx).main();
        assert_eq!(route, Route::Server { session: sid(1) });
    });
}

fn dm(id: i64) -> Arc<owncord_client::types::DmRow> {
    Arc::new(owncord_client::types::DmRow {
        id: ch(id),
        name: Arc::from(""),
        is_group: false,
        peers: Arc::new([owncord_client::types::DmPeer {
            id: UserId::new(id + 1000).unwrap(),
            username: Arc::from("ann"),
            display_name: Arc::from(""),
            avatar: Arc::from(""),
            status: owncord_client::types::UserStatus::Online,
        }]),
        owner: None,
        icon: Arc::from(""),
        last_message: None,
        last_author: None,
        preview: owncord_client::types::rich_of(""),
        last_at: Arc::from(""),
    })
}

fn unread(c: i64, n: u32) -> DeltaKind {
    let mut row = owncord_client::types::UnreadRow::default();
    row.unread = n;
    DeltaKind::UnreadChanged {
        channel: ch(c),
        unread: row,
    }
}

/// The DM list reaches the Direct entity; the counters of a sign-in open
/// no tab, a later message does, and a closed DM loses its tab.
#[gpui::test]
fn dm_counters_bring_tabs_back_after_the_sign_in(cx: &mut TestAppContext) {
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let group = |rev: u64, deltas: Vec<DeltaKind>| DeltaGroup::new(sid(1), Rev(rev), deltas);
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.apply_group(tree(sid(1)), cx);
            m.navigator.update(cx, |n, _| n.open_channel(sid(1), ch(1)));
            m.apply_group(
                group(
                    2,
                    vec![
                        DeltaKind::DmsChanged {
                            dms: Arc::new([dm(40), dm(41)]),
                        },
                        unread(40, 3),
                    ],
                ),
                cx,
            );
        });
        let m = models.read(cx);
        assert_eq!(m.direct.read(cx).entries(sid(1)).len(), 2);
        assert!(m.navigator.read(cx).dm_tabs().is_empty());
        models.update(cx, |m, cx| m.apply_group(group(3, vec![unread(41, 1)]), cx));
        assert_eq!(models.read(cx).navigator.read(cx).dm_tabs(), [ch(41)]);
        models.update(cx, |m, cx| {
            m.apply_group(
                group(
                    4,
                    vec![
                        DeltaKind::ChannelRemoved { channel: ch(41) },
                        DeltaKind::DmsChanged {
                            dms: Arc::new([dm(40)]),
                        },
                    ],
                ),
                cx,
            );
        });
        assert!(models.read(cx).navigator.read(cx).dm_tabs().is_empty());
    });
}

/// What the window looked like comes back: the DM tabs of each server with
/// its next sign-in, also when its DM list came first, and a hidden member
/// list at once. Edge case: a sign-out keeps the saved tabs, for that account
/// only.
#[gpui::test]
fn tabs_and_the_member_list_come_back_at_the_next_start(cx: &mut TestAppContext) {
    use owncord_viewmodel::Layout;
    let dms = |rev, ids: &[i64]| {
        let dms = ids.iter().map(|id| dm(*id)).collect();
        DeltaGroup::new(sid(1), Rev(rev), vec![DeltaKind::DmsChanged { dms }])
    };
    let start = |layout: Layout, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            let saved = models.read(cx).layout.clone();
            saved.update(cx, |l, _| *l = layout);
            let follow = ViewModels::follow_layout(&models, cx);
            (models, follow)
        })
    };
    let sign_in = |models: &gpui::Entity<ViewModels>, user, cx: &mut TestAppContext| {
        cx.update(|cx| {
            models.update(cx, |m, cx| {
                m.servers.update(cx, |s, _| {
                    s.signed_in("a", "A", sid(1));
                    s.set_user(sid(1), UserId::new(user).unwrap());
                });
                m.navigator.update(cx, |n, _| n.open_server(sid(1)));
                m.signed_in(sid(1), cx);
            });
        });
        cx.run_until_parked();
    };
    let tabs = |models: &gpui::Entity<ViewModels>, cx: &mut TestAppContext| {
        cx.update(|cx| models.read(cx).navigator.read(cx).dm_tabs().to_vec())
    };

    let (models, _follow) = start(Layout::default(), cx);
    sign_in(&models, 7, cx);
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.apply_group(dms(1, &[40, 41, 42]), cx);
            m.navigator.update(cx, |n, cx| {
                for id in [40, 41, 42] {
                    n.open_dm_popup(ch(id));
                }
                n.toggle_members();
                cx.notify();
            });
            m.recent_emoji.update(cx, |r, cx| {
                r.used(":wave:");
                cx.notify();
            });
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            let end = vec![DeltaKind::SessionEnded];
            m.apply_group(DeltaGroup::new(sid(1), Rev(2), end), cx)
        });
    });
    cx.run_until_parked();
    let layout = cx.update(|cx| {
        let layout = models.read(cx).layout.clone();
        layout.update(cx, |l, _| std::mem::take(l))
    });
    let of = |user| layout.dm_tabs("a", UserId::new(user).unwrap());
    assert_eq!(of(7), [ch(42), ch(41), ch(40)]);
    assert!(of(8).is_empty(), "another account on this server");
    assert!(layout.members_hidden());

    // 41 was closed on another device meanwhile; its list comes first.
    let (models, _follow) = start(layout, cx);
    let open = cx.update(|cx| models.read(cx).navigator.read(cx).members_open());
    assert!(!open);
    let recent = cx.update(|cx| models.read(cx).recent_emoji.read(cx).list().to_vec());
    assert_eq!(recent, [Arc::from(":wave:")]);
    cx.update(|cx| models.update(cx, |m, cx| m.apply_group(dms(1, &[40, 42]), cx)));
    cx.run_until_parked();
    sign_in(&models, 7, cx);
    assert_eq!(tabs(&models, cx), [ch(42), ch(40)]);
}

/// `after_turn` runs once per turn, after the turn's groups were applied,
/// and `open_window` never creates a window.
#[gpui::test]
fn after_turn_sees_the_applied_groups(cx: &mut TestAppContext) {
    let wake = Arc::new(Wake::new());
    let w = Arc::clone(&wake);
    let acc = Arc::new(SharedAccumulator::new(move || w.wake()));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let seen: Rc<RefCell<Vec<usize>>> = Rc::default();
    let log = Rc::clone(&seen);
    let watched = models.clone();
    let _pump = cx.update(|cx| {
        start_pump(
            &models,
            Arc::clone(&acc),
            wake,
            move |cx| {
                log.borrow_mut()
                    .push(watched.read(cx).shown_tree().read(cx).text_channels().len())
            },
            cx,
        )
    });
    cx.update(|cx| assert!(models.read(cx).open_window(WindowKey(ch(2))).is_none()));
    acc.push(tree(sid(2)));
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), vec![2]);
    cx.update(|cx| assert!(models.read(cx).open_window(WindowKey(ch(2))).is_none()));
}

fn in_voice(user: i64, chan: i64) -> VoiceStateRow {
    VoiceStateRow {
        channel_id: ch(chan),
        user_id: UserId::new(user).unwrap(),
        muted: false,
        deafened: false,
        server_muted: false,
        server_deafened: false,
        camera: false,
        screenshare: false,
    }
}

/// A roster delta lists participants under their channel in arrival
/// order; the user's own ring lights only while their call is connected
/// and speaking, and goes when the call moves to another device.
#[gpui::test]
fn the_voice_roster_reaches_the_tree_and_the_own_ring_follows_the_call(cx: &mut TestAppContext) {
    let s = sid(2);
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let roster = |rows: Vec<VoiceStateRow>| {
        DeltaGroup::new(
            s,
            Rev(2),
            vec![DeltaKind::VoiceRosterChanged {
                roster: Arc::from(rows),
                counts: RosterCounts::default(),
            }],
        )
    };
    let people = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            models
                .read(cx)
                .shown_tree()
                .read(cx)
                .voice_participants(ch(2))
                .iter()
                .map(|p| (p.user.get(), p.speaking))
                .collect::<Vec<_>>()
        })
    };
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |l, _| {
                l.signed_in("a:1", "a:1", s);
                l.set_user(s, UserId::new(7).unwrap());
            });
            m.apply_group(tree(s), cx);
            m.apply_group(roster(vec![in_voice(9, 2), in_voice(7, 2)]), cx);
            m.apply_group(
                roster(vec![in_voice(9, 2), in_voice(7, 2), in_voice(3, 2)]),
                cx,
            );
        });
    });
    assert_eq!(people(cx), [(7, false), (9, false), (3, false)]);

    let owner = VoiceOwner {
        session_id: s,
        channel: ch(2),
        join_attempt: JoinAttempt(1),
        request_id: RequestId::from_random_bytes([4; 16]),
    };
    let held = |state: EngineState, speaking: &[i64]| CallStatus::Held {
        owner,
        media: CallMedia {
            state: Some(state),
            was_connected: true,
            speaking: speaking.iter().filter_map(|u| UserId::new(*u)).collect(),
            ..CallMedia::default()
        },
        moved: false,
    };
    let set = |cx: &mut TestAppContext, status: CallStatus| {
        cx.update(|cx| {
            models.update(cx, |m, cx| {
                m.set_call_status(status, std::time::Instant::now(), cx)
            })
        });
    };
    set(cx, held(EngineState::Connected { secured: true }, &[3, 7]));
    assert_eq!(people(cx), [(7, true), (9, false), (3, true)]);
    set(cx, held(EngineState::Reconnecting, &[]));
    assert_eq!(people(cx), [(7, false), (9, false), (3, false)]);
    set(cx, held(EngineState::Connected { secured: true }, &[3, 7]));
    // The call moved to another device: the panel closes, the ring goes.
    set(cx, CallStatus::Idle);
    assert_eq!(people(cx), [(7, false), (9, false), (3, false)]);
    cx.update(|cx| {
        assert!(
            models
                .read(cx)
                .voice
                .read(cx)
                .panel(std::time::Instant::now())
                .is_none()
        );
    });
}

/// The user opens the server of `session`.
fn show(models: &gpui::Entity<ViewModels>, cx: &mut TestAppContext, session: SessionId) {
    cx.update(|cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            assert!(n.open_server(session));
            cx.notify();
        });
    });
    cx.run_until_parked();
}

fn moderated_row(user: i64, chan: i64, server_muted: bool) -> VoiceStateRow {
    VoiceStateRow {
        server_muted,
        ..in_voice(user, chan)
    }
}

/// Each session keeps its own roster: the tree lists the roster of the
/// session it shows, a session with none lists nobody (a first `ready`
/// with nobody in voice sends no roster), another session's roster
/// changes nothing shown, and the call's moderation comes from the call's
/// own session.
#[gpui::test]
fn rosters_are_kept_per_session(cx: &mut TestAppContext) {
    let (a, b) = (sid(2), sid(3));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let roster = |s: SessionId, rows: Vec<VoiceStateRow>| {
        DeltaGroup::new(
            s,
            Rev(2),
            vec![DeltaKind::VoiceRosterChanged {
                roster: Arc::from(rows),
                counts: RosterCounts::default(),
            }],
        )
    };
    let people = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            models
                .read(cx)
                .shown_tree()
                .read(cx)
                .voice_participants(ch(2))
                .iter()
                .map(|p| p.user.get())
                .collect::<Vec<_>>()
        })
    };
    let apply = |cx: &mut TestAppContext, g: DeltaGroup| {
        cx.update(|cx| models.update(cx, |m, cx| m.apply_group(g, cx)));
    };
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |l, _| {
                l.signed_in("a:1", "a:1", a);
                l.set_user(a, UserId::new(7).unwrap());
                l.signed_in("b:1", "b:1", b);
                l.set_user(b, UserId::new(7).unwrap());
            });
        });
    });
    apply(cx, tree(a));
    apply(cx, roster(a, vec![in_voice(7, 2), in_voice(9, 2)]));
    assert_eq!(people(cx), [7, 9]);
    apply(cx, tree(b));
    assert_eq!(people(cx), [7, 9], "a is still shown");
    show(&models, cx, b);
    assert!(people(cx).is_empty(), "b has nobody in voice");
    apply(cx, roster(a, vec![in_voice(7, 2)]));
    assert!(people(cx).is_empty(), "a's roster is not b's");
    apply(cx, roster(b, vec![in_voice(4, 2)]));
    assert_eq!(people(cx), [4]);
    show(&models, cx, a);
    assert_eq!(people(cx), [7], "a's latest");

    // The call is on a; a moderator mutes the user there.
    let owner = VoiceOwner {
        session_id: a,
        channel: ch(2),
        join_attempt: JoinAttempt(1),
        request_id: RequestId::from_random_bytes([4; 16]),
    };
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.set_call_status(
                CallStatus::Held {
                    owner,
                    media: CallMedia::default(),
                    moved: false,
                },
                std::time::Instant::now(),
                cx,
            );
        });
    });
    apply(cx, roster(b, vec![moderated_row(7, 2, true)]));
    let moderation = |cx: &mut TestAppContext| cx.update(|cx| models.read(cx).moderation(cx));
    assert!(!moderation(cx).muted, "b's row is not the call's");
    apply(cx, roster(a, vec![moderated_row(7, 2, true)]));
    assert!(moderation(cx).muted);
    let now = std::time::Instant::now();
    let sent = cx.update(|cx| models.update(cx, |m, cx| m.toggle_mute(now, cx)));
    assert!(
        sent.is_empty(),
        "a moderator's mute is not the user's to lift"
    );
    apply(cx, roster(a, vec![moderated_row(7, 2, false)]));
    assert!(!moderation(cx).muted);
}

/// A call status change that only the panel shows (a round trip) leaves
/// the tree alone; the ring's change rebuilds it.
#[gpui::test]
fn only_a_ring_change_rebuilds_the_tree(cx: &mut TestAppContext) {
    let s = sid(2);
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |l, _| {
                l.signed_in("a:1", "a:1", s);
                l.set_user(s, UserId::new(7).unwrap());
            });
            m.apply_group(tree(s), cx);
            m.apply_group(
                DeltaGroup::new(
                    s,
                    Rev(2),
                    vec![DeltaKind::VoiceRosterChanged {
                        roster: Arc::from(vec![in_voice(7, 2)]),
                        counts: RosterCounts::default(),
                    }],
                ),
                cx,
            );
        });
    });
    let notes = Rc::new(Cell::new(0));
    let n = Rc::clone(&notes);
    let _sub = cx.update(|cx| {
        let tree = models.read(cx).shown_tree().clone();
        cx.observe(&tree, move |_, _| n.set(n.get() + 1))
    });
    let owner = VoiceOwner {
        session_id: s,
        channel: ch(2),
        join_attempt: JoinAttempt(1),
        request_id: RequestId::from_random_bytes([4; 16]),
    };
    let set = |cx: &mut TestAppContext, speaking: bool, rtt: u32| {
        cx.update(|cx| {
            models.update(cx, |m, cx| {
                m.set_call_status(
                    CallStatus::Held {
                        owner,
                        media: CallMedia {
                            state: Some(EngineState::Connected { secured: true }),
                            speaking: speaking
                                .then(|| UserId::new(7).unwrap())
                                .into_iter()
                                .collect(),
                            rtt_ms: Some(rtt),
                            ..CallMedia::default()
                        },
                        moved: false,
                    },
                    std::time::Instant::now(),
                    cx,
                );
            });
        });
        cx.run_until_parked();
    };
    set(cx, false, 20);
    set(cx, false, 25);
    assert_eq!(notes.get(), 0);
    set(cx, true, 25);
    assert_eq!(notes.get(), 1);
}

fn request_row(id: i64) -> Arc<owncord_client::types::RequestRow> {
    use owncord_client::types::{DmRequestId, RequestRow, RequestSender};
    Arc::new(RequestRow {
        id: DmRequestId::new(id).unwrap(),
        channel: ch(100 + id),
        sender: RequestSender {
            id: UserId::new(20 + id).unwrap(),
            username: Arc::from("stranger"),
            display_name: Arc::from(""),
        },
        preview: None,
        created_at: Arc::from(""),
    })
}

fn requests_group(
    s: SessionId,
    rev: u64,
    rows: Vec<Arc<owncord_client::types::RequestRow>>,
) -> DeltaGroup {
    DeltaGroup::new(
        s,
        Rev(rev),
        vec![DeltaKind::DmRequestsChanged {
            requests: rows.into(),
        }],
    )
}

/// The waiting message requests (D-136) reach their own entity and wake
/// nothing else, in particular not the DM list; an ended session forgets
/// them.
#[gpui::test]
fn requests_reach_their_entity_alone_and_go_with_the_session(cx: &mut TestAppContext) {
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let (req_notes, dm_notes) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (r, d) = (Rc::clone(&req_notes), Rc::clone(&dm_notes));
    let _subs = cx.update(|cx| {
        let (requests, direct) = models.update(cx, |m, _| (m.requests.clone(), m.direct.clone()));
        (
            cx.observe(&requests, move |_, _| r.set(r.get() + 1)),
            cx.observe(&direct, move |_, _| d.set(d.get() + 1)),
        )
    });

    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                requests_group(sid(1), 2, vec![request_row(2), request_row(1)]),
                cx,
            )
        })
    });
    cx.run_until_parked();
    assert_eq!((req_notes.get(), dm_notes.get()), (1, 0));
    cx.update(|cx| {
        let m = models.read(cx);
        assert_eq!(m.requests.read(cx).count(sid(1)), 2);
        assert_eq!(m.requests.read(cx).count(sid(2)), 0);
    });

    // The same list again changes nothing and wakes nobody.
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                requests_group(sid(1), 3, vec![request_row(2), request_row(1)]),
                cx,
            )
        })
    });
    cx.run_until_parked();
    assert_eq!(req_notes.get(), 1);

    // The session's end empties the list and wakes it once.
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(sid(1), Rev(4), vec![DeltaKind::SessionEnded]),
                cx,
            )
        })
    });
    cx.run_until_parked();
    assert_eq!(req_notes.get(), 2);
    cx.update(|cx| {
        let m = models.read(cx);
        assert_eq!(m.requests.read(cx).count(sid(1)), 0);
    });
}

/// A pin list wakes the pins and nothing else, and goes with its session.
#[gpui::test]
fn sidebar_pins_reach_their_own_entity_only(cx: &mut TestAppContext) {
    let s = sid(2);
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let woken = Rc::new(RefCell::new(Vec::new()));
    let _subs = cx.update(|cx| {
        let m = models.read(cx);
        let (pins, direct, tree) = (
            m.sidebar_pins.clone(),
            m.direct.clone(),
            m.shown_tree().clone(),
        );
        let (a, b, c) = (Rc::clone(&woken), Rc::clone(&woken), Rc::clone(&woken));
        [
            cx.observe(&pins, move |_, _| a.borrow_mut().push("pins")),
            cx.observe(&direct, move |_, _| b.borrow_mut().push("direct")),
            cx.observe(&tree, move |_, _| c.borrow_mut().push("tree")),
        ]
    });
    let mut policies = ServerPolicies::default();
    policies.sidebar_pins = true;
    let group = DeltaGroup::new(
        s,
        Rev(1),
        vec![
            DeltaKind::PoliciesChanged {
                policies: Arc::new(policies),
            },
            DeltaKind::SidebarPinsChanged {
                channels: Arc::from([ch(2), ch(1)]),
            },
        ],
    );
    cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    assert_eq!(*woken.borrow(), ["pins"]);
    let pinned = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let m = models.read(cx);
            m.sidebar_pins.read(cx).channels(s).to_vec()
        })
    };
    assert_eq!(pinned(cx), [ch(2), ch(1)]);
    let ended = DeltaGroup::new(s, Rev(2), vec![DeltaKind::SessionEnded]);
    cx.update(|cx| models.update(cx, |m, cx| m.apply_group(ended, cx)));
    assert_eq!(pinned(cx), []);
}

/// Several servers are signed in at once. Channel ids of two servers may be
/// the same, so everything shown comes from the server on screen; one that
/// is not shown keeps its channels and counters but no messages, and goes
/// back to the channel it showed last.
#[gpui::test]
fn two_servers_with_the_same_channel_ids_stay_apart(cx: &mut TestAppContext) {
    let (a, b) = (sid(2), sid(3));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let apply = |cx: &mut TestAppContext, s: SessionId, kinds: Vec<DeltaKind>| {
        let group = DeltaGroup::new(s, Rev(1), kinds);
        cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
        cx.run_until_parked();
    };
    let named = |name: &str| DeltaKind::ChannelTreeChanged {
        channels: Arc::from(vec![channel(1, name), channel(2, "other")]),
    };
    let message = |id: i64| DeltaKind::MessagesAppended {
        window: WindowKey(ch(1)),
        rows: vec![msg(id, 1)],
    };
    let name = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let m = models.read(cx);
            m.shown_tree()
                .read(cx)
                .channel(ch(1))
                .map(|c| c.name.to_string())
        })
    };
    let rows = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let m = models.read(cx);
            m.open_window(WindowKey(ch(1)))
                .map(|w| w.read(cx).rows().len())
        })
    };
    let main = |cx: &mut TestAppContext| cx.update(|cx| models.read(cx).navigator.read(cx).main());
    cx.update(|cx| {
        models.read(cx).servers.clone().update(cx, |l, _| {
            l.signed_in("a:1", "a:1", a);
            l.signed_in("b:1", "b:1", b);
        });
    });
    show(&models, cx, a);
    cx.update(|cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, _| n.open_channel(a, ch(1)));
    });
    apply(cx, a, vec![named("of a"), message(10)]);
    apply(cx, b, vec![named("of b"), message(20), message(21)]);
    assert_eq!((name(cx).as_deref(), rows(cx)), (Some("of a"), Some(1)));

    show(&models, cx, b);
    assert_eq!(main(cx), Route::Server { session: b });
    assert_eq!((name(cx).as_deref(), rows(cx)), (Some("of b"), None));
    apply(cx, a, vec![message(11), unread(1, 4)]);
    assert_eq!(rows(cx), None, "nothing is kept for a");
    let badge = cx.update(|cx| {
        let servers = models.read(cx).servers.read(cx);
        servers.entry(a).map(|e| e.unread)
    });
    assert_eq!(badge, Some(true), "but it still counts");

    show(&models, cx, a);
    let last = Route::Channel {
        session: a,
        channel: ch(1),
    };
    assert_eq!(main(cx), last);
    assert_eq!(name(cx).as_deref(), Some("of a"));

    apply(cx, a, vec![DeltaKind::SessionEnded]);
    assert_eq!(main(cx), Route::Server { session: b }, "b takes over");
    assert_eq!(name(cx).as_deref(), Some("of b"));
    apply(cx, b, vec![DeltaKind::SessionEnded]);
    assert_eq!((main(cx), name(cx)), (Route::Connect, None));
}

/// Logging out of a server that does not answer takes seconds: its tab goes
/// at once, news of it in between brings nothing back, and the server opened
/// again meanwhile keeps its new tab.
#[gpui::test]
fn a_server_that_is_left_goes_before_its_session_ended(cx: &mut TestAppContext) {
    let (a, b, again) = (sid(2), sid(3), sid(4));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let apply = |cx: &mut TestAppContext, s: SessionId, kinds: Vec<DeltaKind>| {
        let group = DeltaGroup::new(s, Rev(1), kinds);
        cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
        cx.run_until_parked();
    };
    let tree = |name: &str| DeltaKind::ChannelTreeChanged {
        channels: Arc::from(vec![channel(1, name)]),
    };
    let tabs = |cx: &mut TestAppContext| -> Vec<SessionId> {
        cx.update(|cx| {
            let list = models.read(cx).servers.read(cx);
            list.entries().iter().filter_map(|e| e.session).collect()
        })
    };
    let main = |cx: &mut TestAppContext| cx.update(|cx| models.read(cx).navigator.read(cx).main());
    let sign_in = |cx: &mut TestAppContext, key: &str, s: SessionId| {
        cx.update(|cx| {
            let servers = models.read(cx).servers.clone();
            servers.update(cx, |l, _| l.signed_in(key, key, s));
        });
    };
    let leave = |cx: &mut TestAppContext, s: SessionId| {
        cx.update(|cx| models.update(cx, |m, cx| m.leave_server(s, cx)));
        cx.run_until_parked();
    };
    sign_in(cx, "a:1", a);
    sign_in(cx, "b:1", b);
    show(&models, cx, a);
    apply(cx, a, vec![tree("of a")]);
    apply(cx, b, vec![tree("of b")]);

    leave(cx, a);
    assert_eq!(tabs(cx), [b]);
    assert_eq!(main(cx), Route::Server { session: b });
    apply(cx, a, vec![unread(1, 4), tree("late")]);
    assert_eq!(tabs(cx), [b]);
    sign_in(cx, "a:1", again);
    show(&models, cx, again);
    apply(cx, a, vec![DeltaKind::SessionEnded]);
    assert_eq!(tabs(cx), [b, again]);
    assert_eq!(main(cx), Route::Server { session: again });

    // The user is to come back from this one: its page stays until then.
    cx.update(|cx| {
        let back = ComeBack {
            server: "a:1".into(),
            user: None,
        };
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, _| n.come_back_to(again, back));
    });
    leave(cx, again);
    assert_eq!(tabs(cx), [b, again]);
}

/// A session ends while the sign-in screen is up (the user signs in again):
/// news of another server in the meantime leaves its channels alone.
#[gpui::test]
fn a_server_keeps_its_channels_while_another_one_signs_in_again(cx: &mut TestAppContext) {
    let (a, b) = (sid(2), sid(3));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let apply = |cx: &mut TestAppContext, s: SessionId, kind: DeltaKind| {
        let group = DeltaGroup::new(s, Rev(1), vec![kind]);
        cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
        cx.run_until_parked();
    };
    let named = |name: &str| DeltaKind::ChannelTreeChanged {
        channels: Arc::from(vec![channel(1, name)]),
    };
    let name = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let m = models.read(cx);
            m.shown_tree()
                .read(cx)
                .channel(ch(1))
                .map(|c| c.name.to_string())
        })
    };
    cx.update(|cx| {
        models.read(cx).servers.clone().update(cx, |l, _| {
            l.signed_in("a:1", "a:1", a);
            l.signed_in("b:1", "b:1", b);
        });
    });
    show(&models, cx, a);
    apply(cx, a, named("of a"));
    apply(cx, b, named("of b"));
    cx.update(|cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.show_connect();
            cx.notify();
        });
    });
    apply(cx, a, DeltaKind::SessionEnded);
    apply(cx, b, unread(1, 1));
    // A new session of the first server is shown, then the other one.
    let next = sid(4);
    apply(cx, next, named("of a, again"));
    show(&models, cx, next);
    assert_eq!(name(cx).as_deref(), Some("of a, again"));
    show(&models, cx, b);
    assert_eq!(name(cx).as_deref(), Some("of b"));
    show(&models, cx, next);
    assert_eq!(name(cx).as_deref(), Some("of a, again"));
}

/// A muted channel leaves the tab's dot, never its mentions; a level of
/// "nothing" drops a channel's mentions. A change of either counts again, on
/// a server that is not shown too.
#[gpui::test]
fn mutes_and_levels_decide_what_the_tab_shows(cx: &mut TestAppContext) {
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let _levels = cx.update(|cx| ViewModels::follow_levels(&models, cx));
    let tab = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.update(|cx| {
            let e = &models.read(cx).servers.read(cx).entries()[0];
            (e.unread, e.mentions)
        })
    };
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| {
                s.signed_in("a", "A", sid(1));
                s.signed_in("b", "B", sid(2));
            });
            m.apply_group(tree(sid(2)), cx);
            m.apply_group(tree(sid(1)), cx);
        });
        let mut unread = UnreadRow::default();
        unread.unread = 3;
        unread.mentions = 2;
        let channel = ch(1);
        let waits = vec![DeltaKind::UnreadChanged { channel, unread }];
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(sid(1), Rev(9), waits), cx)
        });
    });
    assert_eq!(tab(cx), (true, 2));
    let levels = cx.update(|cx| models.read(cx).notify_levels.clone());
    levels.update(cx, |l, cx| l.mute("a", ch(1), None, cx));
    assert_eq!(tab(cx), (false, 2), "a mention passes the mute");
    levels.update(cx, |l, cx| {
        l.unmute("a", ch(1), cx);
        l.set_channel_level("a", ch(1), Some(Level::Nothing), cx);
    });
    assert_eq!(tab(cx), (true, 0));
    levels.update(cx, |l, cx| l.set_channel_level("a", ch(1), None, cx));
    assert_eq!(tab(cx), (true, 2));
}

/// A voice channel's session, a DM call's state and the roster behind it
/// reach their view models, each server its own, and go with the session.
#[gpui::test]
fn calls_and_voice_sessions_follow_their_server(cx: &mut TestAppContext) {
    let (a, b) = (sid(1), sid(2));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let mut rev = 0;
    let mut apply = |cx: &mut TestAppContext, s: SessionId, kinds: Vec<DeltaKind>| {
        rev += 1;
        cx.update(|cx| {
            models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(s, Rev(rev), kinds), cx)
            })
        })
    };
    let rooms = |text: &str| DeltaKind::VoiceRoomsChanged {
        rooms: Arc::from([VoiceRoom {
            channel: ch(2),
            started_at_ms: Some(5),
            status: Arc::from(text),
            status_by: None,
        }]),
    };
    let status = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let tree = models.read(cx).shown_tree().read(cx);
            tree.voice_room(ch(2)).map(|r| r.status.to_string())
        })
    };
    // Before the tree that names the channel: kept until it comes.
    apply(cx, a, vec![rooms("on a")]);
    assert_eq!(status(cx), None);
    cx.update(|cx| models.update(cx, |m, cx| m.apply_group(tree(a), cx)));
    assert_eq!(status(cx).as_deref(), Some("on a"));
    let told = Rc::new(Cell::new(0));
    let t = Rc::clone(&told);
    let _sub = cx.update(|cx| {
        let shown = models.read(cx).shown_tree().clone();
        cx.observe(&shown, move |_, _| t.set(t.get() + 1))
    });
    apply(cx, b, vec![rooms("on b")]);
    cx.run_until_parked();
    assert_eq!(told.get(), 0, "another server's rooms");
    assert_eq!(status(cx).as_deref(), Some("on a"));

    let ring = IncomingCall {
        channel: ch(50),
        from: UserId::new(9).unwrap(),
        username: Arc::from("ann"),
        until: std::time::Instant::now(),
    };
    let calls = DeltaKind::CallsChanged {
        calls: Arc::new(CallsView {
            incoming: Some(ring.clone()),
            ..CallsView::default()
        }),
    };
    let dm = Arc::new(DmRow {
        id: ch(50),
        name: Arc::from(""),
        is_group: false,
        peers: Arc::from([]),
        owner: None,
        icon: Arc::from(""),
        last_message: None,
        last_author: None,
        preview: owncord_client::types::rich_of(""),
        last_at: Arc::from(""),
    });
    apply(
        cx,
        b,
        vec![DeltaKind::DmsChanged {
            dms: Arc::from([dm]),
        }],
    );
    let view = |s, cx: &mut TestAppContext| cx.update(|cx| models.read(cx).dm_call(s, ch(50), cx));
    assert_eq!(view(b, cx), DmCallView::None);
    apply(cx, b, vec![calls]);
    assert_eq!(view(b, cx), DmCallView::Incoming(ring));
    assert_eq!(view(a, cx), DmCallView::None, "no such DM there");
    apply(cx, b, vec![DeltaKind::SessionEnded]);
    cx.update(|cx| assert!(models.read(cx).calls.read(cx).incoming().is_none()));
}

/// A call on a server that is not shown names its people from that server's
/// member list, not from the shown one's, and follows a rename there.
#[gpui::test]
fn a_call_on_another_server_keeps_its_names(cx: &mut TestAppContext) {
    use owncord_client::types::{MemberRow, PresenceRow, UserStatus};
    let (a, b) = (sid(2), sid(3));
    let nine = UserId::new(9).unwrap();
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let apply = |cx: &mut TestAppContext, s: SessionId, kind: DeltaKind| {
        let group = DeltaGroup::new(s, Rev(2), vec![kind]);
        cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    };
    let members = |name: &str| DeltaKind::MembersSnapshot {
        members: Arc::from(vec![(
            Arc::new(MemberRow::new(nine, name)),
            Arc::new(PresenceRow::new(UserStatus::Online)),
        )]),
    };
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |l, _| {
                l.signed_in("a:1", "a:1", a);
                l.signed_in("b:1", "b:1", b);
            });
            m.apply_group(tree(a), cx);
            m.apply_group(tree(b), cx);
        });
    });
    apply(cx, a, members("ann"));
    apply(cx, b, members("bea"));
    show(&models, cx, b);
    let owner = VoiceOwner {
        session_id: a,
        channel: ch(2),
        join_attempt: JoinAttempt(1),
        request_id: RequestId::from_random_bytes([4; 16]),
    };
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.set_call_status(
                CallStatus::Held {
                    owner,
                    media: CallMedia::default(),
                    moved: false,
                },
                std::time::Instant::now(),
                cx,
            );
        });
    });
    apply(
        cx,
        a,
        DeltaKind::VoiceRosterChanged {
            roster: Arc::from(vec![in_voice(9, 2)]),
            counts: RosterCounts::default(),
        },
    );
    let name = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let grid = models.read(cx).call_grid.read(cx);
            grid.person(nine).map(|p| p.name.to_string())
        })
    };
    let username = cx.update(|cx| models.read(cx).username(a, nine, cx));
    assert_eq!(username.as_deref(), Some("ann"));
    assert_eq!(name(cx).as_deref(), Some("ann"));
    apply(
        cx,
        a,
        DeltaKind::MemberChanged {
            row: Arc::new(MemberRow::new(nine, "anna")),
        },
    );
    assert_eq!(name(cx).as_deref(), Some("anna"));
}

/// A sign-in that was not asked about at launch only knows the login name:
/// the user bar shows the display name once the members are here, on a server
/// that is not shown too, and follows a change of it.
#[gpui::test]
fn the_viewer_is_named_as_their_member_row(cx: &mut TestAppContext) {
    use owncord_client::types::{MemberRow, PresenceRow, UserStatus};
    let (a, b) = (sid(2), sid(3));
    let (me, other) = (UserId::new(9).unwrap(), UserId::new(4).unwrap());
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let apply = |cx: &mut TestAppContext, s: SessionId, kind: DeltaKind| {
        let group = DeltaGroup::new(s, Rev(2), vec![kind]);
        cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    };
    let row = |id: UserId, shown: &str| {
        Arc::new(MemberRow::new(id, "login").with_display_name(Some(shown)))
    };
    let members = || DeltaKind::MembersSnapshot {
        members: [row(other, "Bea"), row(me, "Ann")]
            .map(|r| (r, Arc::new(PresenceRow::new(UserStatus::Online))))
            .into(),
    };
    let open = |cx: &mut TestAppContext, key: &str, s: SessionId| {
        cx.update(|cx| {
            models.update(cx, |m, cx| {
                m.servers.update(cx, |l, _| {
                    l.signed_in(key, key, s);
                    l.set_user_name(s, "login");
                    l.set_user(s, me);
                });
                m.signed_in(s, cx);
            });
        });
    };
    let name = |cx: &mut TestAppContext, s: SessionId| {
        let servers = cx.update(|cx| models.read(cx).servers.read(cx).clone());
        servers.entry(s).unwrap().user_name.clone().unwrap()
    };

    open(cx, "a:1", a);
    assert_eq!(&*name(cx, a), "login");
    apply(cx, a, members());
    assert_eq!(&*name(cx, a), "Ann");

    // Edge case: the members are here before the tab is.
    apply(cx, b, members());
    open(cx, "b:1", b);
    assert_eq!(&*name(cx, b), "Ann");

    for s in [a, b] {
        let row = |id, shown| DeltaKind::MemberChanged {
            row: row(id, shown),
        };
        apply(cx, s, row(other, "Beatrix"));
        assert_eq!(&*name(cx, s), "Ann");
        apply(cx, s, row(me, "Anna"));
        assert_eq!(&*name(cx, s), "Anna");
    }
}

fn one_thread(replies: i64) -> DeltaKind {
    let info: owncord_client::types::ThreadInfo = serde_json::from_value(serde_json::json!({
        "id": 60, "parent_id": 1, "name": "map vote", "starter_message_id": 9,
        "archived": false, "locked": false, "auto_archive_minutes": 1440,
        "message_count": replies, "created_at": "2026-12-19T10:00:00Z"
    }))
    .unwrap();
    let row = owncord_client::types::ThreadRow::from_wire(&info, Some(true));
    DeltaKind::ThreadsChanged {
        threads: Arc::from([Arc::new(row)]),
    }
}

fn typing(c: i64, users: &[i64]) -> DeltaKind {
    DeltaKind::TypingChanged {
        channel: ch(c),
        users: users.iter().map(|u| UserId::new(*u).unwrap()).collect(),
    }
}

/// D-585: counters, typing, threads and voice rosters are told of only when
/// the screen may show the change, and kept all the same. A call that rings
/// is told of whatever its server.
#[gpui::test]
fn what_does_not_show_is_kept_and_told_to_nobody(cx: &mut TestAppContext) {
    let (here, away) = (sid(1), sid(2));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let told = Rc::new(RefCell::new(Vec::new()));
    let _subs = cx.update(|cx| {
        let m = models.read(cx);
        let (activity, threads, calls) = (m.activity.clone(), m.threads.clone(), m.calls.clone());
        let note = |name: &'static str| {
            let told = Rc::clone(&told);
            move || told.borrow_mut().push(name)
        };
        let (a, t, c) = (note("activity"), note("threads"), note("calls"));
        [
            cx.observe(&activity, move |_, _| a()),
            cx.observe(&threads, move |_, _| t()),
            cx.observe(&calls, move |_, _| c()),
        ]
    });
    let apply = |cx: &mut TestAppContext, s: SessionId, kind: DeltaKind| {
        let group = DeltaGroup::new(s, Rev(2), vec![kind]);
        cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
        cx.run_until_parked();
        std::mem::take(&mut *told.borrow_mut())
    };
    let none: [&str; 0] = [];
    let roster = |user| DeltaKind::VoiceRosterChanged {
        roster: Arc::from([in_voice(user, 2)]),
        counts: RosterCounts::default(),
    };
    let at = |unread: u32, last: i64| {
        let mut row = UnreadRow::default();
        (row.unread, row.last_message) = (unread, MessageId::new(last));
        DeltaKind::UnreadChanged {
            channel: ch(2),
            unread: row,
        }
    };
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.apply_group(tree(here), cx);
            m.apply_group(tree(away), cx);
        });
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_channel(here, ch(1));
            cx.notify();
        });
    });
    apply(
        cx,
        here,
        DeltaKind::DmsChanged {
            dms: Arc::new([dm(40), dm(41)]),
        },
    );

    // The other server.
    assert_eq!(apply(cx, away, at(3, 5)), none);
    assert_eq!(apply(cx, away, typing(1, &[8])), none);
    assert_eq!(apply(cx, away, one_thread(1)), none);
    assert_eq!(apply(cx, away, roster(8)), none);
    cx.update(|cx| {
        let m = models.read(cx);
        assert_eq!(m.activity.read(cx).unread(away, ch(2)), (3, 0));
        assert_eq!(m.activity.read(cx).typing(away, ch(1)).len(), 1);
        assert_eq!(m.threads.read(cx).all(away).len(), 1);
        assert!(m.voice_row(away, UserId::new(8).unwrap()).is_some());
    });
    let ring = IncomingCall {
        channel: ch(50),
        from: UserId::new(9).unwrap(),
        username: Arc::from("ann"),
        until: std::time::Instant::now(),
    };
    let calls = CallsView {
        incoming: Some(ring),
        ..CallsView::default()
    };
    let calls = DeltaKind::CallsChanged {
        calls: Arc::new(calls),
    };
    assert_eq!(apply(cx, away, calls), ["calls"]);

    // The one on screen. At the cap only the pointer to the newest moves.
    assert_eq!(apply(cx, here, at(100, 5)), ["activity"]);
    assert_eq!(apply(cx, here, at(100, 6)), none);
    assert_eq!(apply(cx, here, at(0, 6)), ["activity"]);
    assert_eq!(apply(cx, here, one_thread(1)), ["threads", "activity"]);
    assert_eq!(apply(cx, here, one_thread(2)), ["threads"]);
    assert_eq!(apply(cx, here, roster(8)), ["calls"]);
    assert_eq!(apply(cx, here, typing(1, &[8])), ["activity"]);
    assert_eq!(apply(cx, here, typing(1, &[])), ["activity"]);
    assert_eq!(apply(cx, here, typing(2, &[8])), none, "another channel");
    assert_eq!(
        apply(cx, here, typing(40, &[8])),
        none,
        "a DM without a tab"
    );
    assert_eq!(apply(cx, here, unread(41, 1)), ["activity"]);
    assert_eq!(apply(cx, here, typing(41, &[8])), ["activity"], "with one");
}

/// The own name is the member list's, so a change shows without signing in
/// again; before that list comes it is the name of the sign-in.
#[gpui::test]
fn the_own_name_follows_the_member_list(cx: &mut TestAppContext) {
    use owncord_client::types::{MemberRow, PresenceRow, UserStatus};
    let (a, me) = (sid(2), UserId::new(1).unwrap());
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let apply = |cx: &mut TestAppContext, rev: u64, kind: DeltaKind| {
        let group = DeltaGroup::new(a, Rev(rev), vec![kind]);
        cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    };
    let name = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let m = models.read(cx);
            let entry = m.servers.read(cx).entry(a).unwrap().clone();
            m.own_name(&entry, cx).map(|n| n.to_string())
        })
    };
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |l, _| {
                l.signed_in("a:1", "a:1", a);
                l.set_user_name(a, "ann");
                l.set_user(a, me);
            });
            m.apply_group(tree(a), cx);
        });
    });
    assert_eq!(name(cx).as_deref(), Some("ann"));
    let row = |name: &str| Arc::new(MemberRow::new(me, "ann").with_display_name(Some(name)));
    let presence = Arc::new(PresenceRow::new(UserStatus::Online));
    let members = Arc::from(vec![(row("Ann"), presence)]);
    apply(cx, 2, DeltaKind::MembersSnapshot { members });
    assert_eq!(name(cx).as_deref(), Some("Ann"));
    apply(cx, 3, DeltaKind::MemberChanged { row: row("Annie") });
    assert_eq!(name(cx).as_deref(), Some("Annie"));
}

#[path = "router/pump_turns.rs"]
mod pump_turns;
#[path = "router/server_dot.rs"]
mod server_dot;
