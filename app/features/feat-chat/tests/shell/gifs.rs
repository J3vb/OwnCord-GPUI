//! The GIFs of the popup, the GIF that waits in the message box, and the
//! buttons at the box's end (UI-124, UI-125).

use feat_chat::ChatBar;
use feat_chat::views::expressions::PickerTab;
use owncord_client::gifs::{Gif, GifError, GifPage, GifsApi};
use owncord_client::images::BoxFuture;
use owncord_client::{ExternalChoice, ProfileStore};
use owncord_services::gifs::GifSource;
use owncord_testutil::{nap, until_blocking};

use super::stickers::open_stickers;
use super::*;

/// A provider of 60 GIFs in pages of 20, and what it was asked.
#[derive(Default)]
struct Provider {
    asked: std::sync::Mutex<Vec<String>>,
    saved: std::sync::Mutex<Vec<Gif>>,
    /// The answer to every page, if it is not a page.
    fails: std::sync::Mutex<Option<GifError>>,
    /// Refuses to save.
    full: std::sync::atomic::AtomicBool,
    /// How often it did.
    refused: std::sync::atomic::AtomicUsize,
    /// Knows no saved GIFs.
    old: std::sync::atomic::AtomicBool,
    /// How often the saved GIFs were read.
    reads: std::sync::atomic::AtomicUsize,
}

fn gif(query: &str, n: usize) -> Gif {
    let url = format!("https://static.klipy.com/{query}/{n}.gif");
    Gif::new(&url, &url, &format!("{query} {n}")).unwrap()
}

impl GifsApi for Provider {
    fn page(&self, query: String, pos: Option<String>) -> BoxFuture<'_, Result<GifPage, GifError>> {
        let from: usize = pos.as_deref().map_or(0, |p| p.parse().unwrap());
        self.asked.lock().unwrap().push(format!("{query}@{from}"));
        let fails = *self.fails.lock().unwrap();
        let answer = match fails {
            Some(e) => Err(e),
            None => Ok(GifPage {
                gifs: (from..from + 20).map(|n| gif(&query, n)).collect(),
                next: (from + 20 < 60).then(|| (from + 20).to_string()),
            }),
        };
        Box::pin(async move { answer })
    }
    fn favorites(&self) -> BoxFuture<'_, Result<Vec<Gif>, GifError>> {
        use std::sync::atomic::Ordering::Relaxed;
        self.reads.fetch_add(1, Relaxed);
        let answer = if self.old.load(Relaxed) {
            Err(GifError::Unsupported)
        } else {
            Ok(self.saved.lock().unwrap().clone())
        };
        Box::pin(async move { answer })
    }
    fn save(&self, gif: Gif) -> BoxFuture<'_, Result<(), GifError>> {
        let full = self.full.load(std::sync::atomic::Ordering::Relaxed);
        if full {
            (self.refused).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        } else {
            self.saved.lock().unwrap().insert(0, gif);
        }
        Box::pin(async move { if full { Err(GifError::Full) } else { Ok(()) } })
    }
    fn unsave(&self, url: Arc<str>) -> BoxFuture<'_, Result<(), GifError>> {
        self.saved.lock().unwrap().retain(|g| g.url != url);
        Box::pin(async move { Ok(()) })
    }
}

struct Source(Arc<Provider>);

impl GifSource for Source {
    fn gifs(&self, session: SessionId) -> Option<Arc<dyn GifsApi>> {
        fixtures::here(session);
        Some(Arc::clone(&self.0) as Arc<dyn GifsApi>)
    }
}

struct Rig {
    shell: Entity<ServerShell>,
    sent: Rc<Sent>,
    vcx: VisualTestContext,
    models: Entity<ViewModels>,
    provider: Arc<Provider>,
}

/// The shell with GIFs, on a server that may load other sites' content as
/// `consent` says.
fn rig(cx: &mut TestAppContext, consent: Option<ExternalChoice>) -> Rig {
    let provider = Arc::new(Provider::default());
    let source = Source(Arc::clone(&provider));
    let profiles = Arc::new(ProfileStore::new(None));
    let key = "chat.example:8443";
    profiles.remember(key, key, "me", None, 0).unwrap();
    profiles.set_external_content(key, consent).unwrap();
    cx.update(|cx| {
        owncord_services::init_gifs(Rc::new(source), cx);
        let consent = owncord_client::Consent::over(profiles);
        owncord_services::init_external_content(consent, cx);
    });
    let (shell, sent, vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    Rig {
        shell,
        sent,
        vcx,
        models,
        provider,
    }
}

impl Rig {
    fn tab(&mut self) -> Option<PickerTab> {
        self.vcx
            .read_entity(&self.shell, |s, cx| Some(s.expressions()?.read(cx).tab()))
    }

    /// The titles in the GIF tab.
    fn shown(&mut self) -> Vec<String> {
        self.vcx.read_entity(&self.shell, |s, cx| {
            let popup = s.expressions().unwrap().read(cx);
            popup.gifs().unwrap().read(cx).shown(cx)
        })
    }

    fn keys(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.vcx.simulate_keystrokes(key);
            self.vcx.run_until_parked();
        }
    }

    fn wait(&mut self, ms: u64) {
        self.vcx.executor().advance_clock(Duration::from_millis(ms));
        self.vcx.run_until_parked();
    }

    fn asked(&self) -> Vec<String> {
        self.provider.asked.lock().unwrap().clone()
    }

    fn sends(&self) -> Vec<String> {
        (self.sent.sends.borrow().iter())
            .map(|s| s.2.clone())
            .collect()
    }
}

/// Ctrl+G shows what is popular; typing searches after a pause and leaves
/// out what was there; a picked GIF waits over the text and goes with it on
/// a line of its own.
#[gpui::test]
fn a_picked_gif_waits_for_the_message(cx: &mut TestAppContext) {
    let mut r = rig(cx, Some(ExternalChoice::Auto));
    r.vcx.simulate_input("look");
    r.keys("ctrl-g");
    assert_eq!(r.tab(), Some(PickerTab::Gifs));
    assert_eq!(r.shown()[0], " 0");
    r.vcx.simulate_input("cat");
    r.wait(299);
    assert_eq!(r.asked()[0], "@0");
    assert!(!r.asked().contains(&"cat@0".to_owned()), "still typing");
    r.wait(2);
    assert_eq!(r.shown()[0], "cat 0");

    click(&mut r.vcx, "gif-1");
    assert_eq!(r.tab(), None, "the popup closed");
    assert!(r.vcx.debug_bounds("gif-chip").is_some());
    assert!(r.sends().is_empty(), "it waits");
    r.keys("enter");
    assert_eq!(r.sends(), ["look\nhttps://static.klipy.com/cat/1.gif"]);
    assert!(r.vcx.debug_bounds("gif-chip").is_none());
}

/// The waiting GIF: a click on it opens the GIFs again, the cross takes it
/// out, Send sends it without a word, and it belongs to its channel.
#[gpui::test]
fn the_waiting_gif_changes_goes_away_and_stays_with_its_channel(cx: &mut TestAppContext) {
    let mut r = rig(cx, Some(ExternalChoice::Auto));
    click(&mut r.vcx, "gif-button");
    r.keys("down enter");
    assert!(r.vcx.debug_bounds("gif-chip").is_some());
    let kept = r.sent.drafts.borrow().last().cloned().unwrap().1;
    assert_eq!(kept.gif.unwrap(), gif("", 0), "kept across a restart");

    click(&mut r.vcx, "gif-chip");
    assert_eq!(r.tab(), Some(PickerTab::Gifs));
    r.keys("escape");
    assert_eq!(r.tab(), None);
    r.keys("alt-down");
    assert!(r.vcx.debug_bounds("gif-chip").is_none(), "another channel");
    r.keys("alt-up");
    assert!(r.vcx.debug_bounds("gif-chip").is_some());

    click(&mut r.vcx, "gif-chip-remove");
    assert!(r.vcx.debug_bounds("gif-chip").is_none());
    click(&mut r.vcx, "send-button");
    assert!(r.sends().is_empty(), "nothing to send");
    r.keys("ctrl-g down enter");
    click(&mut r.vcx, "send-button");
    assert_eq!(r.sends(), ["https://static.klipy.com//0.gif"]);
}

/// "Send GIFs right away": the pick goes out alone, as the reply being
/// written; what is typed stays. One the client refuses comes back.
#[gpui::test]
fn a_gif_can_go_out_at_once(cx: &mut TestAppContext) {
    let mut r = rig(cx, Some(ExternalChoice::Auto));
    let at_once = ChatBar {
        send_gifs_at_once: true,
        ..ChatBar::default()
    };
    r.vcx.update(|_, cx| at_once.set(cx));
    hover(&mut r.vcx, "message-row-9");
    click(&mut r.vcx, "hover-reply-9");
    r.vcx.simulate_input("typed");
    r.keys("ctrl-g down enter");
    let url = "https://static.klipy.com//0.gif";
    let reply = r.sent.replies.borrow()[0].clone();
    assert_eq!((&*reply.1, reply.2.id), (url, row_id(9)));
    assert_eq!(composer_text(&r.shell, &mut r.vcx), "typed");
    assert!(r.vcx.debug_bounds("reply-bar").is_none());

    r.sent.refusal.set(Some(SendRejected::Full));
    r.keys("ctrl-g down enter");
    assert_eq!(r.sends(), [url]);
    assert!(r.vcx.debug_bounds("gif-chip").is_some(), "given back");
    assert_eq!(composer_text(&r.shell, &mut r.vcx), "typed");
}

/// Scrolling down reads the next pages, each once and to the end.
#[gpui::test]
fn the_grid_reads_on_while_it_scrolls(cx: &mut TestAppContext) {
    let mut r = rig(cx, Some(ExternalChoice::Auto));
    r.keys("ctrl-g");
    assert_eq!(r.shown().len(), 20);
    let at = bounds(&mut r.vcx, "gif-0").center();
    for _ in 0..12 {
        r.vcx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(-900.))),
            ..ScrollEvent::default()
        });
        r.vcx.run_until_parked();
    }
    assert_eq!(r.shown().len(), 60);
    assert_eq!(r.asked(), ["@0", "@20", "@40"]);
}

/// The star and F save a GIF for the Favorites; one more than the server
/// takes goes back with the reason.
#[gpui::test]
fn gifs_are_saved_and_taken_out(cx: &mut TestAppContext) {
    let mut r = rig(cx, Some(ExternalChoice::Auto));
    r.keys("ctrl-g down f");
    assert_eq!(r.provider.saved.lock().unwrap().len(), 1);
    click(&mut r.vcx, "gifs-favorites");
    assert_eq!(r.shown(), [" 0"]);
    // The grid has the keys now.
    r.keys("down f");
    assert!(r.shown().is_empty());
    assert!(r.vcx.debug_bounds("gifs-no-favorites").is_some());

    r.provider
        .full
        .store(true, std::sync::atomic::Ordering::Relaxed);
    click(&mut r.vcx, "gifs-trending");
    r.keys("down f");
    assert_eq!(
        toast_texts(&mut r.vcx).last().map(String::as_str),
        Some(&*owncord_ui::Text::new(owncord_ui::Key::GifSavedFull).resolve())
    );
    click(&mut r.vcx, "gifs-favorites");
    assert!(r.shown().is_empty(), "taken back");
}

/// Before the user lets other sites' content load, nothing is asked: the tab
/// has a button for it.
#[gpui::test]
fn no_search_leaves_before_consent(cx: &mut TestAppContext) {
    let mut r = rig(cx, None);
    r.keys("ctrl-g");
    r.vcx.simulate_input("secret");
    r.wait(1000);
    assert!(r.asked().is_empty());
    click(&mut r.vcx, "gifs-load");
    assert!(r.vcx.debug_bounds("external-consent-dialog").is_some());
    assert!(
        r.vcx.debug_bounds("expression-popup").is_none(),
        "the popup does not cover the question"
    );
    click(&mut r.vcx, "external-consent-ask");
    assert_eq!(r.asked(), ["secret@0"]);
    assert_eq!(r.shown()[0], "secret 0");
}

/// A server without GIFs says so once; then the tab is gone and the button
/// is off. A search that failed can be tried again.
#[gpui::test]
fn a_server_without_gifs_says_so(cx: &mut TestAppContext) {
    let mut r = rig(cx, Some(ExternalChoice::Auto));
    *r.provider.fails.lock().unwrap() = Some(GifError::Failed);
    r.keys("ctrl-g");
    assert!(r.vcx.debug_bounds("gifs-failed").is_some());
    *r.provider.fails.lock().unwrap() = Some(GifError::Disabled);
    click(&mut r.vcx, "gifs-retry");
    assert!(r.vcx.debug_bounds("gifs-disabled").is_some());
    r.keys("escape");
    r.keys("ctrl-g");
    assert_eq!(r.tab(), None);
    click(&mut r.vcx, "gif-button");
    assert_eq!(r.tab(), None);
    click(&mut r.vcx, "emoji-button");
    assert!(r.vcx.debug_bounds("picker-tab-gifs").is_none());
}

/// A server that offers no GIFs may have started again with them: after a
/// reconnect the button works again.
#[gpui::test]
fn gifs_are_offered_again_after_a_reconnect(cx: &mut TestAppContext) {
    use owncord_client::types::{AttemptId, ConnectionState};

    let mut r = rig(cx, Some(ExternalChoice::Auto));
    let models = r.models.clone();
    let connected = |r: &mut Rig, on: bool| {
        let attempt = AttemptId(2);
        let state = if on {
            let restart_at = None;
            ConnectionState::Connected {
                attempt,
                restart_at,
            }
        } else {
            ConnectionState::Connecting { attempt }
        };
        r.vcx.update(|_, cx| {
            let servers = r.models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                s.set_state(session(), &state);
                cx.notify();
            });
        });
        r.vcx.run_until_parked();
    };
    r.vcx
        .update(|_, cx| owncord_services::gifs::follow_sessions(&models, cx));
    connected(&mut r, true);
    *r.provider.fails.lock().unwrap() = Some(GifError::Disabled);
    r.keys("ctrl-g");
    r.keys("escape");
    r.keys("ctrl-g");
    assert_eq!(r.tab(), None);

    *r.provider.fails.lock().unwrap() = None;
    connected(&mut r, false);
    r.keys("ctrl-g");
    assert_eq!(r.tab(), None, "still away");
    connected(&mut r, true);
    r.keys("ctrl-g");
    assert!(r.tab().is_some());
}

/// Each button opens its own tab and closes it again; the arrow keys change
/// the tab in the tab row; a button switched off is not drawn.
#[gpui::test]
fn the_buttons_open_their_tabs(cx: &mut TestAppContext) {
    let mut r = rig(cx, Some(ExternalChoice::Auto));
    open_stickers(&mut r.vcx);
    assert_eq!(r.tab(), Some(PickerTab::Stickers));
    click(&mut r.vcx, "emoji-button");
    assert_eq!(r.tab(), Some(PickerTab::Emoji));
    click(&mut r.vcx, "emoji-button");
    assert_eq!(r.tab(), None);
    r.vcx.simulate_input("a");
    assert_eq!(
        composer_text(&r.shell, &mut r.vcx),
        "a",
        "the box has the keys"
    );

    click(&mut r.vcx, "emoji-button");
    // From the search back to the tab row.
    r.keys("shift-tab");
    r.keys("right");
    assert_eq!(r.tab(), Some(PickerTab::Gifs), "round to the first");
    r.keys("end left");
    assert_eq!(r.tab(), Some(PickerTab::Stickers));
    r.keys("left enter shift-tab right");
    assert_eq!(r.tab(), Some(PickerTab::Stickers), "in and out of the GIFs");
    r.keys("escape");

    let bar = ChatBar {
        stickers: false,
        gifs: false,
        ..ChatBar::default()
    };
    r.vcx.update(|_, cx| bar.set(cx));
    r.vcx.run_until_parked();
    open_stickers(&mut r.vcx);
    assert_eq!(r.tab(), None, "the row is gone");
    r.keys("escape");
    assert!(r.vcx.debug_bounds("gif-button").is_none());
    assert!(r.vcx.debug_bounds("emoji-button").is_some());
    r.keys("ctrl-g");
    assert_eq!(r.tab(), Some(PickerTab::Gifs), "the shortcut stays");
}

/// The thread's box has the same popup, and what is picked there goes to the
/// thread.
#[gpui::test]
fn a_gif_picked_in_a_thread_stays_there(cx: &mut TestAppContext) {
    let mut r = rig(cx, Some(ExternalChoice::Auto));
    threads_on(&r.models, &mut r.vcx, 2);
    thread_delta(&r.models, &mut r.vcx, 3, vec![map_vote(true)]);
    click(&mut r.vcx, "thread-chip-3");
    let thread = ch(50);
    assert_eq!(thread_shown(&r.shell, &mut r.vcx), Some(thread));
    click(&mut r.vcx, "thread-gif-button");
    r.keys("down enter enter");
    let sends = r.sent.sends.borrow();
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0].1, thread);
}

/// Presses `star` until `other` is there in its place: a press while the
/// server has not answered the last one does nothing.
fn press_star(vcx: &mut VisualTestContext, star: &'static str, other: &'static str) {
    for _ in 0..3_000 {
        click(vcx, star);
        if vcx.debug_bounds(other).is_some() {
            return;
        }
        nap(Duration::from_millis(10));
    }
    panic!("no {other}");
}

/// A message that is only a GIF shows the GIF without its address, with
/// KLIPY's mark and the star. The star saves it, stays while it is saved,
/// and goes back when the server refuses.
#[gpui::test]
fn a_gif_in_a_message_has_a_star(cx: &mut TestAppContext) {
    let provider = Arc::new(Provider::default());
    let source = Source(Arc::clone(&provider));
    cx.update(|cx| owncord_services::init_gifs(Rc::new(source), cx));
    let url = "https://static.klipy.com/cat/1.gif";
    let (_, mut vcx, models, _, _) = with_pictures(cx, url, &[], 0);
    vcx.update(|_, cx| owncord_services::gifs::follow_sessions(&models, cx));
    assert!(drawn_soon(&mut vcx, "klipy-mark-12-0"));
    let body = bounds(&mut vcx, "message-body-12").size.height;
    let picture = bounds(&mut vcx, "external-image-12-0").size.height;
    assert!(
        body - picture < px(12.),
        "no text above it: {body} {picture}"
    );

    let (off, on) = ("message-gif-star-12-0-off", "message-gif-star-12-0-on");
    let saved = || -> Vec<String> {
        let gifs = provider.saved.lock().unwrap();
        gifs.iter().map(|g| g.url.to_string()).collect()
    };
    press_star(&mut vcx, off, on);
    until_blocking("the server saved it", || saved() == [url]);
    press_star(&mut vcx, on, off);
    until_blocking("the server took it out", || saved().is_empty());

    (provider.full).store(true, std::sync::atomic::Ordering::Relaxed);
    let refused = || provider.refused.load(std::sync::atomic::Ordering::Relaxed);
    until_blocking("the server was asked", || {
        if refused() == 0 && vcx.debug_bounds(off).is_some() {
            click(&mut vcx, off);
        }
        refused() > 0
    });
    assert!(drawn_soon(&mut vcx, off));
}

/// A picture from elsewhere has neither mark nor star, and a server that
/// saves no GIFs is asked once and shows no star.
#[gpui::test]
fn a_star_shows_only_where_it_works(cx: &mut TestAppContext) {
    let provider = Arc::new(Provider::default());
    provider
        .old
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let source = Source(Arc::clone(&provider));
    cx.update(|cx| owncord_services::init_gifs(Rc::new(source), cx));
    let text = "https://i.example.net/a.gif\nhttps://static.klipy.com/cat/1.gif";
    let (_, mut vcx, models, _, _) = with_pictures(cx, text, &[], 0);
    vcx.update(|_, cx| owncord_services::gifs::follow_sessions(&models, cx));
    assert!(drawn_soon(&mut vcx, "klipy-mark-12-1"));
    assert!(vcx.debug_bounds("external-image-12-0").is_some());
    assert!(vcx.debug_bounds("klipy-mark-12-0").is_none());
    vcx.update(|_, cx| models.update(cx, |m, cx| m.redraw_windows(cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("message-gif-star-12-1-off").is_none());
    let reads = provider.reads.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(reads, 1);
}
