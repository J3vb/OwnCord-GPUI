//! The question before an age-restricted channel and the line after it
//! (UI-112).

use super::*;
use owncord_client::ChannelError;
use owncord_client::types::DeltaKind;

const GAMES: i64 = 2;
const LOUNGE: i64 = 10;

/// The sample tree with `restricted` channels: the id, and whether the
/// viewer agreed.
fn restrict(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    restricted: &[(i64, bool)],
) {
    let channels = (fixtures::channels().iter())
        .map(|c| {
            let mut row = (**c).clone();
            if let Some((_, agreed)) = restricted.iter().find(|(id, _)| ch(*id) == row.id) {
                row.nsfw = true;
                row.nsfw_acknowledged = *agreed;
            }
            Arc::new(row)
        })
        .collect();
    apply(models, vcx, rev, DeltaKind::ChannelTreeChanged { channels });
}

fn shown(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

/// The question takes the place of the messages, the box and the pins until
/// the server has the choice. No stray key agrees to it.
#[gpui::test]
fn the_question_stands_in_place_of_the_channel(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    restrict(&models, &mut vcx, 2, &[(GAMES, false)]);
    assert!(shown(&mut vcx, "composer"));
    click(&mut vcx, "channel-2");
    let (gate, pane) = (bounds(&mut vcx, "age-gate"), bounds(&mut vcx, "main-pane"));
    assert!(pane.contains(&gate.center()) && gate.size.width > pane.size.width * 0.9);
    for gone in ["composer", "toggle-pins", "age-bar"] {
        assert!(!shown(&mut vcx, gone), "{gone}");
    }
    assert_eq!(open_channel(&shell, &mut vcx), None, "nothing is read");
    vcx.simulate_keystrokes("enter space");
    vcx.simulate_input("x");
    assert!(sent.age_asks.borrow().is_empty());

    // The search has only the server to look through.
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("snacks");
    vcx.simulate_keystrokes("enter");
    assert!(shown(&mut vcx, "search-scope-server"));
    assert!(!shown(&mut vcx, "search-scope-channel"));

    // The server is asked once, however often the button is pressed.
    let wait = Duration::from_secs(1);
    (sent.age_answers.borrow_mut()).push_back((wait, Err(ChannelError::Failed)));
    click(&mut vcx, "age-view");
    click(&mut vcx, "age-view");
    assert_eq!(*sent.age_asks.borrow(), [(ch(GAMES), true)]);
    assert!(!shown(&mut vcx, "age-failed"));
    vcx.executor().advance_clock(wait);
    vcx.run_until_parked();
    assert!(shown(&mut vcx, "age-failed") && shown(&mut vcx, "age-gate"));

    click(&mut vcx, "age-view");
    assert!(!shown(&mut vcx, "age-failed"));
    restrict(&models, &mut vcx, 3, &[(GAMES, true)]);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(GAMES)));
    assert!(!shown(&mut vcx, "age-gate"));
    vcx.simulate_input("hello");
    assert_eq!(composer_text(&shell, &mut vcx), "hello");
}

/// Go back and Escape show the channel from before, and nothing leads back
/// to the question on its own.
#[gpui::test]
fn going_back_shows_the_channel_from_before(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    click(&mut vcx, "channel-3");
    restrict(&models, &mut vcx, 2, &[(1, false), (GAMES, false)]);
    click(&mut vcx, "channel-2");
    click(&mut vcx, "age-back");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(3)));
    click(&mut vcx, "channel-1");
    assert!(shown(&mut vcx, "age-gate"));
    vcx.simulate_keystrokes("escape");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(3)));

    // Every text channel asks: the server shows none of them.
    let all: Vec<_> = (1..=4).map(|id| (id, false)).collect();
    restrict(&models, &mut vcx, 3, &all);
    assert!(shown(&mut vcx, "age-gate"));
    vcx.simulate_keystrokes("escape");
    assert!(!shown(&mut vcx, "age-gate"));
    assert_eq!(open_channel(&shell, &mut vcx), None);
    assert!(sent.age_asks.borrow().is_empty());
}

/// The line above the messages takes the consent back. The same from
/// another device closes the channel with its thread, and keeps the draft.
#[gpui::test]
fn a_withdrawn_consent_closes_the_channel(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    restrict(&models, &mut vcx, 2, &[(1, true)]);
    thread_delta(&models, &mut vcx, 3, vec![map_vote(false)]);
    click(&mut vcx, "thread-chip-3");
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    click(&mut vcx, "composer");
    vcx.simulate_input("half");
    let (line, composer) = (bounds(&mut vcx, "age-bar"), bounds(&mut vcx, "composer"));
    assert!(line.bottom() < composer.top());

    let refused = (Duration::ZERO, Err(ChannelError::Failed));
    sent.age_answers.borrow_mut().push_back(refused);
    click(&mut vcx, "age-withdraw");
    assert_eq!(*sent.age_asks.borrow(), [(ch(1), false)]);
    assert!(shown(&mut vcx, "age-bar"), "it was not withdrawn");

    let pins = vcx.read_entity(&models, |m, _| m.navigator.clone());
    vcx.update(|_, cx| {
        pins.update(cx, |n, cx| {
            n.toggle_popout(owncord_viewmodel::Popout::Pins);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(shown(&mut vcx, "pins-panel"));
    restrict(&models, &mut vcx, 4, &[(1, false)]);
    assert!(shown(&mut vcx, "age-gate"));
    assert_eq!(thread_shown(&shell, &mut vcx), None);
    assert!(!shown(&mut vcx, "pins-panel"));
    assert_eq!(open_channel(&shell, &mut vcx), None);

    restrict(&models, &mut vcx, 5, &[(1, true)]);
    assert_eq!(composer_text(&shell, &mut vcx), "half");
}

#[gpui::test]
fn the_sidebar_marks_restricted_channels(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(!shown(&mut vcx, "age-mark-2"));
    restrict(&models, &mut vcx, 2, &[(GAMES, false), (LOUNGE, true)]);
    for (mark, row) in [("age-mark-2", "channel-2"), ("age-mark-10", "channel-10")] {
        let (mark, row) = (bounds(&mut vcx, mark), bounds(&mut vcx, row));
        assert!(row.contains(&mark.center()));
    }
    assert!(!shown(&mut vcx, "age-mark-3"));
}

/// Consent for a channel that is not open goes away: its search results,
/// its threads in the sidebar and a dialog with one of its messages go too.
#[gpui::test]
fn what_shows_a_closed_channel_elsewhere_closes(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    restrict(&models, &mut vcx, 2, &[(1, true), (GAMES, true)]);
    thread_delta(&models, &mut vcx, 3, vec![map_vote(true)]);
    assert!(shown(&mut vcx, "followed-thread-50"));
    let page = fixtures::search_page(vec![hit(101, 1, "general", 2, "The lobby link")], None);
    script(&sent, 0, Ok(page));
    search_for(&mut vcx, "lobby");
    click(&mut vcx, "channel-3");
    assert!(vcx.read_entity(&shell, |s, _| s.search_panel_open()));
    restrict(&models, &mut vcx, 4, &[(1, true), (GAMES, false)]);
    assert!(vcx.read_entity(&shell, |s, _| s.search_panel_open()));
    restrict(&models, &mut vcx, 5, &[(1, false)]);
    assert!(!vcx.read_entity(&shell, |s, _| s.search_panel_open()));
    assert!(!shown(&mut vcx, "followed-thread-50"));
    assert!(!shown(&mut vcx, "age-gate"), "another channel is open");

    restrict(&models, &mut vcx, 6, &[]);
    click(&mut vcx, "channel-1");
    hover(&mut vcx, "message-row-11");
    click(&mut vcx, "hover-delete-11");
    assert!(shown(&mut vcx, "delete-message-confirm"));
    restrict(&models, &mut vcx, 7, &[(1, false)]);
    assert!(!shown(&mut vcx, "delete-message-confirm"));
    assert!(shown(&mut vcx, "age-gate"));
}

/// The consent can be taken back with the keyboard, once per answer.
#[gpui::test]
fn the_consent_is_withdrawn_with_the_keyboard(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    restrict(&models, &mut vcx, 2, &[(1, true)]);
    assert!(shown(&mut vcx, "age-bar"));
    let ok = (Duration::from_secs(5), Ok(()));
    sent.age_answers.borrow_mut().push_back(ok);
    // From the message box, Shift+Tab picks a message first.
    row_keys::press(&mut vcx, "shift-tab shift-tab enter");
    assert_eq!(*sent.age_asks.borrow(), [(ch(1), false)]);
    row_keys::press(&mut vcx, "enter");
    assert_eq!(sent.age_asks.borrow().len(), 1, "one ask is under way");
}
