//! YouTube videos that play in their message (D-455).

use std::cell::{Cell, RefCell};
use std::time::Duration;

use gpui::{AnyElement, App, IntoElement as _, Task, Window, div};
use owncord_services::YouTube;
use owncord_services::youtube::{AWAY_CLOSE, OpenPlayer, PlayerHost};

use super::*;

const SERVER: &str = "chat.example:8443";

/// Opens players that take a second to open.
#[derive(Default)]
struct Host {
    asked: RefCell<Vec<String>>,
    /// The players open now.
    open: Rc<Cell<usize>>,
    on_screen: Rc<Cell<bool>>,
    broken: Cell<bool>,
    left_full_screen: Rc<Cell<usize>>,
}

struct Player {
    open: Rc<Cell<usize>>,
    on_screen: Rc<Cell<bool>>,
    left_full_screen: Rc<Cell<usize>>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.open.set(self.open.get() - 1);
    }
}

impl OpenPlayer for Player {
    fn element(&self) -> AnyElement {
        div().into_any_element()
    }

    fn on_screen(&self) -> bool {
        self.on_screen.get()
    }

    fn leave_full_screen(&self) {
        self.left_full_screen.set(self.left_full_screen.get() + 1);
    }
}

impl PlayerHost for Host {
    fn open(&self, video: &str, _: &mut Window, cx: &mut App) -> Task<Option<Box<dyn OpenPlayer>>> {
        self.asked.borrow_mut().push(video.to_owned());
        let (open, on_screen) = (Rc::clone(&self.open), Rc::clone(&self.on_screen));
        let left_full_screen = Rc::clone(&self.left_full_screen);
        let broken = self.broken.get();
        let timer = cx.background_executor().timer(Duration::from_secs(1));
        cx.spawn(async move |_| {
            timer.await;
            open.set(open.get() + 1);
            let player = Player {
                open,
                on_screen,
                left_full_screen,
            };
            (!broken).then(|| Box::new(player) as Box<dyn OpenPlayer>)
        })
    }
}

fn pass(vcx: &mut VisualTestContext, time: Duration) {
    vcx.executor().advance_clock(time);
    vcx.run_until_parked();
}

/// Two messages with a YouTube card the server built (rows 12 and 13), on a
/// saved server with `choice` for content from other sites, and a [`Host`].
fn with_videos(
    cx: &mut TestAppContext,
    choice: Option<owncord_client::ExternalChoice>,
) -> (Rc<Host>, VisualTestContext) {
    use owncord_client::types::{
        DeltaGroup, DeltaKind, LinkCards, LinkPreview, Rev, ServerPolicies,
    };

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    let profiles = Arc::new(owncord_client::ProfileStore::new(None));
    profiles.remember(SERVER, SERVER, "me", None, 0).unwrap();
    let host = Rc::new(Host::default());
    let shared = Rc::clone(&host);
    vcx.update(|_, cx| {
        owncord_services::init_external_content(owncord_client::Consent::over(profiles), cx);
        if let Some(choice) = choice {
            owncord_services::ExternalContent::choose(SERVER, choice, cx);
        }
        owncord_services::init_youtube(shared, cx);
    });
    let links = [
        "https://youtu.be/firstvideo1",
        "https://youtu.be/othervideo2",
    ];
    let mut texts = vec!["hello"; 12];
    texts.extend(links);
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    let rows = links.iter().zip(&rows[12..]).map(|(url, row)| {
        let mut row = (**row).clone();
        row.link_cards = LinkCards {
            version: Arc::from("t"),
            cards: Arc::new([LinkPreview {
                url: (*url).into(),
                title: Some("A video".into()),
                description: None,
                site_name: None,
                image: None,
            }]),
        };
        Arc::new(row)
    });
    let mut policies = ServerPolicies::default();
    policies.link_cards = true;
    let deltas = vec![
        DeltaKind::PoliciesChanged {
            policies: Arc::new(policies),
        },
        DeltaKind::MessagesAppended {
            window: WindowKey(ch(fixtures::GENERAL)),
            rows: rows.collect(),
        },
    ];
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(2), deltas), cx);
        });
    });
    vcx.run_until_parked();
    (host, vcx)
}

/// Play opens the player in the card, once the user let the server's
/// messages load content from other sites; a link under it opens the browser.
#[gpui::test]
fn a_video_plays_in_its_card_after_consent(cx: &mut TestAppContext) {
    let (host, mut vcx) = with_videos(cx, None);
    click(&mut vcx, "video-link-play-13-0");
    assert!(host.asked.borrow().is_empty(), "nothing loads before a yes");
    click(&mut vcx, "external-consent-ask");
    assert_eq!(*host.asked.borrow(), ["othervideo2"]);
    assert!(vcx.debug_bounds("video-link-opening-13-0").is_some());

    pass(&mut vcx, Duration::from_secs(1));
    let player = bounds(&mut vcx, "video-link-player-13-0");
    assert!(player.size.width >= px(200.) && player.size.height >= px(200.));
    assert!(vcx.debug_bounds("video-link-play-13-0").is_none());
    assert_eq!(vcx.opened_url(), None);

    click(&mut vcx, "video-link-browser-13-0");
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("https://youtu.be/othervideo2")
    );
}

/// Edge case: a second video is played while the first player still opens.
/// Only the second ever plays.
#[gpui::test]
fn playing_another_video_gives_up_the_first(cx: &mut TestAppContext) {
    let (host, mut vcx) = with_videos(cx, Some(owncord_client::ExternalChoice::Auto));
    click(&mut vcx, "video-link-play-12-0");
    pass(&mut vcx, Duration::from_millis(500));
    click(&mut vcx, "video-link-play-13-0");
    assert!(vcx.debug_bounds("video-link-play-12-0").is_some());
    // The player of the first is there before that of the second.
    pass(&mut vcx, Duration::from_millis(600));
    assert!(vcx.debug_bounds("video-link-opening-13-0").is_some());
    pass(&mut vcx, Duration::from_millis(1400));
    assert!(vcx.debug_bounds("video-link-player-12-0").is_none());
    assert!(vcx.debug_bounds("video-link-player-13-0").is_some());
    assert_eq!(host.open.get(), 1);

    click(&mut vcx, "video-link-play-12-0");
    pass(&mut vcx, Duration::from_secs(1));
    assert!(vcx.debug_bounds("video-link-player-12-0").is_some());
    assert!(vcx.debug_bounds("video-link-player-13-0").is_none());
    assert_eq!(host.open.get(), 1, "the player before it closed");
}

/// Edge case: the card leaves the screen while its video plays, by scrolling
/// or by another channel. The player closes when it stays away.
#[gpui::test]
fn a_player_that_stays_away_closes(cx: &mut TestAppContext) {
    let (host, mut vcx) = with_videos(cx, Some(owncord_client::ExternalChoice::Auto));
    host.on_screen.set(true);
    click(&mut vcx, "video-link-play-13-0");
    pass(&mut vcx, Duration::from_secs(1));
    for _ in 0..3 {
        pass(&mut vcx, AWAY_CLOSE);
    }
    assert_eq!(host.open.get(), 1, "on screen it stays");

    host.on_screen.set(false);
    pass(&mut vcx, AWAY_CLOSE / 2);
    host.on_screen.set(true);
    pass(&mut vcx, AWAY_CLOSE / 2);
    host.on_screen.set(false);
    pass(&mut vcx, AWAY_CLOSE / 2);
    assert_eq!(host.open.get(), 1, "back in time it stays");

    pass(&mut vcx, AWAY_CLOSE);
    assert_eq!(host.open.get(), 0);
    assert!(vcx.debug_bounds("video-link-play-13-0").is_some());
}

/// A player that cannot open leaves the video to the browser.
#[gpui::test]
fn a_video_without_a_player_opens_the_browser(cx: &mut TestAppContext) {
    let (host, mut vcx) = with_videos(cx, Some(owncord_client::ExternalChoice::Auto));
    host.broken.set(true);
    click(&mut vcx, "video-link-play-13-0");
    pass(&mut vcx, Duration::from_secs(1));
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("https://youtu.be/othervideo2")
    );
    assert!(vcx.debug_bounds("video-link-play-13-0").is_some());
}

/// The player's full screen button fills the screen with it; the button again
/// or Escape puts it back in its card and the window as it was.
#[gpui::test]
fn a_video_fills_the_screen_and_comes_back(cx: &mut TestAppContext) {
    let (host, mut vcx) = with_videos(cx, Some(owncord_client::ExternalChoice::Auto));
    click(&mut vcx, "video-link-play-13-0");
    pass(&mut vcx, Duration::from_secs(1));
    let full = |vcx: &mut VisualTestContext, on: bool| {
        vcx.update(|_, cx| YouTube::set_full_screen(on, cx));
        vcx.run_until_parked();
    };

    full(&mut vcx, true);
    let screen = bounds(&mut vcx, "video-full-screen");
    assert_eq!(
        screen.size,
        vcx.update(|window, _| window.viewport_size()),
        "over the whole window"
    );
    assert!(vcx.debug_bounds("video-link-player-13-0").is_none());
    assert!(vcx.update(|window, _| window.is_fullscreen()));
    full(&mut vcx, false);
    assert!(vcx.debug_bounds("video-full-screen").is_none());
    assert!(vcx.debug_bounds("video-link-player-13-0").is_some());
    assert!(!vcx.update(|window, _| window.is_fullscreen()));

    full(&mut vcx, true);
    assert_eq!(host.left_full_screen.get(), 0);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(host.left_full_screen.get(), 1, "the player is told");
    assert!(vcx.debug_bounds("video-full-screen").is_none());
    assert!(!vcx.update(|window, _| window.is_fullscreen()));

    full(&mut vcx, true);
    vcx.update(|_, cx| YouTube::close(cx));
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("video-full-screen").is_none(),
        "it ends with the player"
    );
    assert!(!vcx.update(|window, _| window.is_fullscreen()));
}

/// Signing out, or the window going away, ends the video at once, and with it
/// the full screen it asked for.
#[gpui::test]
fn a_video_ends_with_the_screen_it_is_on(cx: &mut TestAppContext) {
    let (host, mut vcx) = with_videos(cx, Some(owncord_client::ExternalChoice::Auto));
    host.on_screen.set(true);
    click(&mut vcx, "video-link-play-13-0");
    pass(&mut vcx, Duration::from_secs(1));
    vcx.update(|_, cx| YouTube::set_full_screen(true, cx));
    vcx.run_until_parked();
    assert!(vcx.update(|window, _| window.is_fullscreen()));

    vcx.update(|window, cx| {
        window.replace_root(cx, |_, _| gpui::Empty);
    });
    vcx.run_until_parked();
    assert_eq!(host.open.get(), 0);
    assert!(!vcx.update(|window, _| window.is_fullscreen()));
}
