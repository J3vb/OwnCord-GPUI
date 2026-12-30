//! Videos in messages (UI-250): they play in their card and over the whole
//! screen.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use owncord_client::clips::{AudioOut, AudioStream, Fill};
use owncord_client::images::{BoxFuture, TransportError};
use owncord_client::types::{DeltaKind, MessageKey};
use owncord_client::videos::{MediaPart, PartFetch};
use owncord_services::Clips;
use owncord_services::clips::ClipView;

use super::*;

/// The server's videos.
#[derive(Default)]
struct Server {
    away: AtomicBool,
    asked: AtomicUsize,
}

struct Files(Arc<Server>);

impl PartFetch for Files {
    fn fetch_part(
        &self,
        of: SessionId,
        id: String,
        range: Range<u64>,
        _: u64,
    ) -> BoxFuture<'static, Result<MediaPart, TransportError>> {
        assert_eq!(of, session());
        let server = Arc::clone(&self.0);
        Box::pin(async move {
            server.asked.fetch_add(1, Ordering::SeqCst);
            if server.away.load(Ordering::SeqCst) {
                return Err(TransportError::Http {
                    status: 404,
                    api_code: None,
                });
            }
            let file: &[u8] = if id.starts_with("iphone") {
                include_bytes!(
                    "../../../../../crates/owncord-client/tests/fixtures/videos/hevc.mov"
                )
            } else {
                include_bytes!(
                    "../../../../../crates/owncord-client/tests/fixtures/videos/h264.mp4"
                )
            };
            let total = file.len() as u64;
            let end = range.end.min(total);
            Ok(MediaPart {
                start: range.start,
                total,
                bytes: file[range.start as usize..end as usize].to_vec(),
            })
        })
    }
}

/// An output that asks for no sound: a video stands still at its place.
struct Out;

struct Stream;

impl AudioStream for Stream {
    fn failed(&self) -> bool {
        false
    }
}

impl AudioOut for Out {
    fn start(&self, _: Fill) -> Box<dyn AudioStream> {
        Box::new(Stream)
    }
}

/// The videos `ids` in row 12.
fn with_videos(cx: &mut TestAppContext, ids: &[&str]) -> (Arc<Server>, VisualTestContext) {
    let (server, _, vcx, _) = shell_with_videos(cx, ids);
    (server, vcx)
}

fn shell_with_videos(
    cx: &mut TestAppContext,
    ids: &[&str],
) -> (
    Arc<Server>,
    Entity<ServerShell>,
    VisualTestContext,
    Entity<ViewModels>,
) {
    let server = Arc::new(Server::default());
    let files = Arc::new(Files(Arc::clone(&server)));
    cx.update(|cx| {
        owncord_services::init_videos(files, cx);
        owncord_services::init_clips(Arc::new(NoClips), Arc::new(Out), cx);
    });
    let (shell, vcx, models, _, _) = with_pictures(cx, "trip", ids, 0);
    (server, shell, vcx, models)
}

struct NoClips;

impl owncord_client::clips::ClipFetch for NoClips {
    fn fetch_clip(
        &self,
        of: SessionId,
        _: String,
        _: u64,
    ) -> BoxFuture<'static, Result<owncord_client::images::MediaReply, TransportError>> {
        assert_eq!(of, session());
        Box::pin(async { Err(TransportError::Closed) })
    }
}

/// Waits (in real time: a load ends on tokio) until `done`.
#[expect(
    clippy::disallowed_methods,
    reason = "the videos load on real runtime threads, outside the test clock"
)]
fn soon(vcx: &mut VisualTestContext, done: impl Fn(&mut VisualTestContext) -> bool) -> bool {
    for _ in 0..500 {
        vcx.run_until_parked();
        if done(vcx) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn state(vcx: &mut VisualTestContext, id: &str) -> ClipView {
    vcx.update(|_, cx| Clips::state(session(), id, cx))
}

/// Whether video `id` is loaded, and whether it plays.
fn plays(vcx: &mut VisualTestContext, id: &str) -> Option<bool> {
    match state(vcx, id) {
        ClipView::Active { head, .. } => Some(head.is_playing()),
        _ => None,
    }
}

fn place(vcx: &mut VisualTestContext, id: &str) -> f32 {
    match state(vcx, id) {
        ClipView::Active { head, .. } => head.fraction(),
        _ => panic!("{id} is not loaded"),
    }
}

/// The card has the shape of the video once its first picture is there.
fn has_poster(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    soon(vcx, |vcx| bounds(vcx, name).size.width == px(120.))
}

/// Presses the full screen button; on a card as small as this one the
/// download button is over most of it.
fn click_fill(vcx: &mut VisualTestContext) {
    let b = bounds(vcx, "video-fill-12-0");
    vcx.simulate_click(point(b.center().x, b.bottom() - px(4.)), Modifiers::none());
    vcx.run_until_parked();
}

/// A press on the picture plays and pauses, and so does the button; a press
/// on the line jumps there.
#[gpui::test]
fn a_video_plays_in_its_message(cx: &mut TestAppContext) {
    let (_, mut vcx) = with_videos(cx, &["one.mp4"]);
    assert!(has_poster(&mut vcx, "video-player-12-0"));
    click(&mut vcx, "video-player-12-0");
    assert!(soon(&mut vcx, |vcx| plays(vcx, "one-mp4") == Some(true)));
    click(&mut vcx, "video-player-12-0");
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(false));
    click(&mut vcx, "video-play-12-0");
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(true), "pressed once");
    click(&mut vcx, "video-seek-12-0");
    assert!((place(&mut vcx, "one-mp4") - 0.5).abs() < 0.05);
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(true), "only a jump");
}

/// Its button lets it fill the screen, where it plays on; Escape or the
/// button puts it back in its card and the window as it was.
#[gpui::test]
fn a_video_fills_the_screen_and_plays_on(cx: &mut TestAppContext) {
    let (_, mut vcx) = with_videos(cx, &["one.mp4"]);
    assert!(has_poster(&mut vcx, "video-player-12-0"));
    click_fill(&mut vcx);
    assert!(soon(&mut vcx, |vcx| plays(vcx, "one-mp4") == Some(true)));
    let screen = bounds(&mut vcx, "video-full-player-0-0");
    assert_eq!(screen.size, vcx.update(|w, _| w.viewport_size()));
    assert!(vcx.update(|w, _| w.is_fullscreen()));

    click(&mut vcx, "video-full-mute-0-0");
    assert_eq!(vcx.update(|_, cx| Clips::volume(cx)), 0.);
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(true), "only the sound");
    click(&mut vcx, "video-full-player-0-0");
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(false));

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("video-full-screen").is_none());
    assert!(!vcx.update(|w, _| w.is_fullscreen()));
    click_fill(&mut vcx);
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(false), "as it was");
    click(&mut vcx, "video-full-fill-0-0");
    assert!(vcx.debug_bounds("video-full-screen").is_none());
    assert!(!vcx.update(|w, _| w.is_fullscreen()));
}

/// The button that saves a video stops that while it runs, and is no press on
/// the video.
#[gpui::test]
fn saving_a_video_can_be_stopped(cx: &mut TestAppContext) {
    let saver = Arc::new(super::files::Endless::default());
    cx.update(|cx| owncord_services::init_downloads(saver, cx));
    let (_, mut vcx) = with_videos(cx, &["one.mp4"]);
    assert!(has_poster(&mut vcx, "video-player-12-0"));
    click(&mut vcx, "download-save-one-mp4");
    vcx.simulate_new_path_selection(|_| Some("one.mp4".into()));
    assert!(drawn_soon(&mut vcx, "download-stop-one-mp4"));
    click(&mut vcx, "download-stop-one-mp4");
    assert!(vcx.debug_bounds("download-stop-one-mp4").is_none());
    assert!(matches!(state(&mut vcx, "one-mp4"), ClipView::Idle));
}

/// Edge case: signing out, or the window going away, while a video fills the
/// screen.
#[gpui::test]
fn a_full_screen_ends_with_the_window(cx: &mut TestAppContext) {
    let (_, mut vcx) = with_videos(cx, &["one.mp4"]);
    assert!(has_poster(&mut vcx, "video-player-12-0"));
    click_fill(&mut vcx);
    assert!(vcx.update(|w, _| w.is_fullscreen()));
    vcx.update(|w, cx| {
        w.replace_root(cx, |_, _| gpui::Empty);
    });
    vcx.run_until_parked();
    assert!(!vcx.update(|w, _| w.is_fullscreen()));
}

/// Of two videos one plays; the other keeps its place.
#[gpui::test]
fn a_video_left_for_another_keeps_its_place(cx: &mut TestAppContext) {
    let (_, mut vcx) = with_videos(cx, &["one.mp4", "two.mp4"]);
    assert!(has_poster(&mut vcx, "video-player-12-0"));
    assert!(has_poster(&mut vcx, "video-player-12-1"));
    // The cards got their shape, and the newest message is still in view.
    let gap = bounds(&mut vcx, "composer").top() - bounds(&mut vcx, "video-player-12-1").bottom();
    assert!(gap > px(0.) && gap < px(80.), "{gap:?}");
    click(&mut vcx, "video-player-12-0");
    assert!(soon(&mut vcx, |vcx| plays(vcx, "one-mp4") == Some(true)));
    click(&mut vcx, "video-seek-12-0");
    click(&mut vcx, "video-player-12-1");
    assert!(soon(&mut vcx, |vcx| plays(vcx, "two-mp4") == Some(true)));
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(false));
    assert!((place(&mut vcx, "one-mp4") - 0.5).abs() < 0.05);
    click(&mut vcx, "video-player-12-0");
    assert!(soon(&mut vcx, |vcx| plays(vcx, "one-mp4") == Some(true)));
    assert!((place(&mut vcx, "one-mp4") - 0.5).abs() < 0.05);
}

/// A video of a format this client does not know opens in the system's
/// player.
#[gpui::test]
fn a_video_of_another_format_offers_the_other_player(cx: &mut TestAppContext) {
    let (_, mut vcx) = with_videos(cx, &["iphone.mp4"]);
    assert!(drawn_soon(&mut vcx, "video-poster-12-0"));
    assert!(vcx.debug_bounds("video-player-12-0").is_none());
}

/// A covered spoiler is not fetched, and its cover has the size of its card.
#[gpui::test]
fn a_covered_video_is_not_fetched(cx: &mut TestAppContext) {
    let (server, mut vcx) = with_videos(cx, &["SPOILER_one.mp4"]);
    // The size the server gave.
    let covered = bounds(&mut vcx, "video-spoiler-12-0").size;
    assert_eq!(covered, size(px(400.), px(300.)));
    // A narrow window shrinks it and keeps its shape.
    vcx.simulate_resize(size(px(400.), px(720.)));
    vcx.run_until_parked();
    let narrow = bounds(&mut vcx, "video-spoiler-12-0");
    let shape = narrow.size.width / narrow.size.height;
    assert!(narrow.size.width < px(400.) && (shape - 4. / 3.).abs() < 0.01);
    let gap = bounds(&mut vcx, "composer").top() - narrow.bottom();
    assert!(gap > px(0.) && gap < px(80.), "{narrow:?} {gap:?}");
    assert_eq!(server.asked.load(Ordering::SeqCst), 0);
    click(&mut vcx, "video-spoiler-12-0");
    assert!(has_poster(&mut vcx, "video-player-12-0"));
}

/// Edge case: the video does not arrive. It can be tried again.
#[gpui::test]
fn a_video_that_did_not_arrive_can_be_tried_again(cx: &mut TestAppContext) {
    let (server, mut vcx) = with_videos(cx, &["one.mp4"]);
    assert!(has_poster(&mut vcx, "video-player-12-0"));
    server.away.store(true, Ordering::SeqCst);
    click(&mut vcx, "video-player-12-0");
    assert!(soon(&mut vcx, |vcx| {
        matches!(state(vcx, "one-mp4"), ClipView::Failed)
    }));
    assert!(vcx.debug_bounds("video-note-12-0").is_some());
    server.away.store(false, Ordering::SeqCst);
    click(&mut vcx, "video-player-12-0");
    assert!(soon(&mut vcx, |vcx| plays(vcx, "one-mp4") == Some(true)));
    assert!(vcx.debug_bounds("video-note-12-0").is_none());
}

/// Space and the arrows are for the video that was pressed, until something
/// beside it is.
#[gpui::test]
fn keys_steer_the_video_that_was_pressed(cx: &mut TestAppContext) {
    let (_, shell, mut vcx, models) = shell_with_videos(cx, &["one.mp4"]);
    assert!(has_poster(&mut vcx, "video-player-12-0"));
    click(&mut vcx, "video-player-12-0");
    assert!(soon(&mut vcx, |vcx| plays(vcx, "one-mp4") == Some(true)));
    vcx.simulate_keystrokes("space");
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(false));
    click(&mut vcx, "video-seek-12-0");
    vcx.simulate_keystrokes("right right right");
    assert!((place(&mut vcx, "one-mp4") - 0.53).abs() < 0.005);
    // The video is one row higher now.
    let removed = DeltaKind::MessageRemoved {
        window: WindowKey(ch(fixtures::GENERAL)),
        key: MessageKey::Server(row_id(0)),
    };
    apply(&models, &mut vcx, 3, removed);
    vcx.simulate_keystrokes("right");
    assert!((place(&mut vcx, "one-mp4") - 0.54).abs() < 0.005);
    vcx.simulate_keystrokes("down");
    assert!((vcx.update(|_, cx| Clips::volume(cx)) - 0.95).abs() < 0.001);

    // Over the whole screen too.
    click(&mut vcx, "video-fill-11-0");
    vcx.simulate_keystrokes("space");
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(true));
    vcx.simulate_keystrokes("space escape home");
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(false));
    assert!(place(&mut vcx, "one-mp4") < 0.005);

    // A space in the message box is text.
    click(&mut vcx, "composer");
    vcx.simulate_keystrokes("space");
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(false));
    // A letter goes there, and leaves the video alone.
    click(&mut vcx, "video-seek-11-0");
    vcx.simulate_keystrokes("a space");
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(false));
    assert_eq!(composer_text(&shell, &mut vcx), " a ");
}

/// What is typed after a press on a video in a thread is for the thread, also
/// once the video scrolled away.
#[gpui::test]
fn a_letter_after_a_video_in_a_thread_goes_to_the_thread(cx: &mut TestAppContext) {
    let (_, shell, mut vcx, models) = shell_with_videos(cx, &[]);
    thread_delta(&models, &mut vcx, 3, vec![map_vote(true)]);
    vcx.simulate_resize(size(px(1280.), px(1200.)));
    click(&mut vcx, "thread-chip-3");
    let mut rows = fixtures::messages(50, 60).to_vec();
    let mut last = (*rows[59]).clone();
    last.attachments = Arc::from(vec![pics::picture("one.mp4")]);
    rows[59] = Arc::new(last);
    super::threads::replies(&models, &mut vcx, 4, &rows.into());
    assert!(has_poster(&mut vcx, "video-player-59-0"));
    let texts = |vcx: &mut VisualTestContext| {
        let panel = vcx.read_entity(&shell, |s, _| s.thread_panel().clone());
        let thread = vcx.update(|_, cx| panel.read(cx).composer().value(cx).to_string());
        (composer_text(&shell, vcx), thread)
    };
    click(&mut vcx, "video-player-59-0");
    assert!(soon(&mut vcx, |vcx| plays(vcx, "one-mp4") == Some(true)));
    vcx.simulate_keystrokes("h");
    assert_eq!(texts(&mut vcx), (String::new(), "h".into()));

    click(&mut vcx, "video-player-59-0");
    let position = bounds(&mut vcx, "video-player-59-0").center();
    for _ in 0..4 {
        vcx.simulate_event(gpui::ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(900.))),
            ..Default::default()
        });
        vcx.run_until_parked();
    }
    assert!(vcx.debug_bounds("video-player-59-0").is_none());
    vcx.simulate_keystrokes("i");
    assert_eq!(texts(&mut vcx), (String::new(), "hi".into()));
}

/// Tab stops at the buttons of a video in the picked message only.
#[gpui::test]
fn tab_passes_the_videos_of_other_messages(cx: &mut TestAppContext) {
    let (_, mut vcx) = with_videos(cx, &["one.mp4"]);
    assert!(has_poster(&mut vcx, "video-player-12-0"));
    let mut on_video = |keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        vcx.update(|w, _| w.context_stack().iter().any(|c| c.contains("Video")))
    };
    // From the message box to the message, and to the parts of it.
    assert!(!on_video("shift-tab"), "at the message");
    assert!(on_video("tab"));
    // Away from it, and once around the window.
    assert!(!on_video("escape escape"));
    assert!((0..60).all(|_| !on_video("tab")));
}

/// Of the videos that others took over from, the last pictures of the newest
/// ones are kept.
#[gpui::test]
fn only_so_many_last_pictures_are_kept(cx: &mut TestAppContext) {
    let (_, mut vcx) = with_videos(cx, &[]);
    let ids: Vec<_> = (0..10).map(|n| format!("v{n}.mp4")).collect();
    let pictures = |vcx: &mut VisualTestContext, id: &str| {
        let id = id.replace('.', "-");
        vcx.update(|_, cx| {
            Clips::video(session(), &id, cx).is_some_and(|v| v.screen.read(cx).has_picture())
        })
    };
    for id in &ids {
        vcx.update(|_, cx| Clips::toggle(session(), &pics::picture(id), None, cx));
        assert!(soon(&mut vcx, |vcx| pictures(vcx, id)), "{id}");
    }
    let kept: Vec<_> = ids.iter().map(|id| pictures(&mut vcx, id)).collect();
    assert!(!kept[0] && kept[1..].iter().all(|k| *k), "{kept:?}");
    // The one left longest ago keeps its picture while it loads again.
    vcx.update(|_, cx| Clips::toggle(session(), &pics::picture(&ids[1]), None, cx));
    assert!(pictures(&mut vcx, &ids[1]));
    // One that lost its picture gets a new one.
    vcx.update(|_, cx| Clips::toggle(session(), &pics::picture(&ids[0]), None, cx));
    assert!(soon(&mut vcx, |vcx| pictures(vcx, &ids[0])));
}

/// Edge case: the sound is there, and the first picture is still on its way.
/// The video is on screen all the time, so it does not pause.
#[gpui::test]
fn a_video_that_waits_for_its_first_picture_plays_on(cx: &mut TestAppContext) {
    let (_, mut vcx) = with_videos(cx, &["one.mp4"]);
    assert!(has_poster(&mut vcx, "video-player-12-0"));
    click(&mut vcx, "video-player-12-0");
    assert!(soon(&mut vcx, |vcx| plays(vcx, "one-mp4") == Some(true)));
    for _ in 0..12 {
        vcx.update(|_, cx| {
            let video = Clips::video(session(), "one-mp4", cx).unwrap();
            video.screen.update(cx, |s, cx| s.clear(cx));
        });
        vcx.executor().advance_clock(Duration::from_millis(250));
        vcx.run_until_parked();
    }
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(true));
}

/// Edge case: the reader scrolls on while a video plays. It pauses once it
/// was out of view for a moment, and not before.
#[gpui::test]
fn a_video_out_of_view_pauses(cx: &mut TestAppContext) {
    let (_, mut vcx) = with_videos(cx, &["one.mp4"]);
    assert!(has_poster(&mut vcx, "video-player-12-0"));
    click(&mut vcx, "video-player-12-0");
    assert!(soon(&mut vcx, |vcx| plays(vcx, "one-mp4") == Some(true)));
    let pass = |vcx: &mut VisualTestContext, looks: usize| {
        for _ in 0..looks {
            vcx.executor().advance_clock(Duration::from_millis(250));
            vcx.run_until_parked();
        }
    };
    pass(&mut vcx, 12);
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(true), "in view");

    vcx.simulate_resize(size(px(1280.), px(320.)));
    let over = bounds(&mut vcx, "video-player-12-0").center();
    vcx.simulate_event(gpui::ScrollEvent {
        position: over,
        delta: ScrollDelta::Pixels(point(px(0.), px(2_000.))),
        ..Default::default()
    });
    vcx.run_until_parked();
    pass(&mut vcx, 3);
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(true), "a moment");
    pass(&mut vcx, 4);
    assert_eq!(plays(&mut vcx, "one-mp4"), Some(false));
}
