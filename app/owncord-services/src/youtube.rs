//! YouTube videos playing in their message (D-455): one at a time. The app
//! brings what opens the player ([`PlayerHost`]); on a system without one
//! the card opens the browser. A player that is not on screen pauses by
//! itself, and closes when it stays away for [`AWAY_CLOSE`], as its processes
//! take over 100 MB.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AnyElement, App, EntityId, Global, Task, Window};
use owncord_client::types::{MessageKey, SessionId};

/// How often a player is asked whether its card shows.
const CHECK: Duration = Duration::from_secs(30);

/// How long a player stays open while it is not on screen: scrolled away, in
/// another channel, or in a window that is hidden. Its place in the video is
/// lost when it closes.
pub const AWAY_CLOSE: Duration = Duration::from_secs(5 * 60);

/// A video in a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoKey {
    /// The session the message is from.
    pub session: SessionId,
    /// The list the message is drawn in: a thread's first message is in two.
    pub list: EntityId,
    /// The message.
    pub message: MessageKey,
    /// The place of the video among the embeds under it.
    pub place: usize,
    /// Its link. An edit can put another video in the same place.
    pub url: Arc<str>,
}

/// An open player. Dropping it closes it.
pub trait OpenPlayer {
    /// The player, filling its parent.
    fn element(&self) -> AnyElement;
    /// Whether any of it was on screen in the last frame.
    fn on_screen(&self) -> bool;
    /// Ends the full screen the user turned on in it.
    fn leave_full_screen(&self);
}

/// Opens players.
pub trait PlayerHost {
    /// Opens a player for the YouTube video `video` in `window` and starts
    /// it; `None` when that failed. Dropping the task gives up.
    fn open(
        &self,
        video: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Option<Box<dyn OpenPlayer>>>;
}

/// A video as its card shows it.
pub enum VideoView {
    /// Not playing.
    Still,
    /// Its player is opening.
    Opening,
    /// Playing or paused, in this player.
    Player(AnyElement),
    /// Its player fills the screen, not the card.
    FullScreen,
}

struct Current {
    key: VideoKey,
    /// Which press on play it is of.
    turn: u64,
    /// `None` while it opens.
    player: Option<Box<dyn OpenPlayer>>,
    full_screen: bool,
    /// Opens the player, then closes it once it is away for long.
    _task: Task<()>,
}

/// The app's YouTube player.
pub struct YouTube {
    host: Rc<dyn PlayerHost>,
    current: Option<Current>,
    turns: u64,
}

impl Global for YouTube {}

/// Lets YouTube cards play in place; without it they open the browser.
pub fn init_youtube(host: Rc<dyn PlayerHost>, cx: &mut App) {
    cx.set_global(YouTube {
        host,
        current: None,
        turns: 0,
    });
}

impl YouTube {
    /// Whether videos play in place here.
    pub fn plays_here(cx: &App) -> bool {
        cx.has_global::<Self>()
    }

    /// The video `key` as its card shows it.
    pub fn view(key: &VideoKey, cx: &App) -> VideoView {
        let current = cx.try_global::<Self>().and_then(|y| y.current.as_ref());
        match current {
            Some(c) if c.key == *key && c.full_screen => VideoView::FullScreen,
            Some(c) if c.key == *key => c
                .player
                .as_ref()
                .map_or(VideoView::Opening, |p| VideoView::Player(p.element())),
            _ => VideoView::Still,
        }
    }

    /// Plays `video` in the card `key`, closing any other player. Opens its
    /// link in the browser when no player opens.
    pub fn play(key: VideoKey, video: &str, window: &mut Window, cx: &mut App) {
        let Some(host) = cx.try_global::<Self>().map(|y| Rc::clone(&y.host)) else {
            cx.open_url(&key.url);
            return;
        };
        // It leaves the screen now, which pauses it, and closes once the next
        // one is open: the two share their processes, and opening one while
        // those of the other end can fail.
        let this = cx.global_mut::<Self>();
        this.turns += 1;
        let (turn, before) = (this.turns, this.current.take());
        let opening = host.open(video, window, cx);
        let url = key.url.clone();
        let task = cx.spawn(async move |cx| {
            let opened = opening.await;
            drop(before);
            if !cx.update(|cx| Self::is_current(turn, cx)) {
                // Play was pressed again meanwhile, which ends this task
                // once its own player is open.
                let _held = opened;
                return std::future::pending().await;
            }
            let Some(player) = opened else {
                cx.update(|cx| {
                    Self::close(cx);
                    cx.open_url(&url);
                });
                return;
            };
            cx.update(|cx| {
                if let Some(c) = &mut cx.global_mut::<Self>().current {
                    c.player = Some(player);
                }
                cx.refresh_windows();
            });
            let mut away = Duration::ZERO;
            while away < AWAY_CLOSE {
                cx.background_executor().timer(CHECK).await;
                away = if cx.update(|cx| Self::on_screen(cx)) {
                    Duration::ZERO
                } else {
                    away + CHECK
                };
            }
            cx.update(|cx| {
                // Not the one that took its place and opens now.
                if Self::is_current(turn, cx) {
                    Self::close(cx);
                }
            });
        });
        cx.global_mut::<Self>().current = Some(Current {
            key,
            turn,
            player: None,
            full_screen: false,
            _task: task,
        });
        cx.refresh_windows();
    }

    fn is_current(turn: u64, cx: &App) -> bool {
        let current = &cx.global::<Self>().current;
        current.as_ref().is_some_and(|c| c.turn == turn)
    }

    /// The player while it fills the screen.
    pub fn full_screen(cx: &App) -> Option<AnyElement> {
        let current = cx.try_global::<Self>()?.current.as_ref()?;
        let player = current.player.as_ref().filter(|_| current.full_screen)?;
        Some(player.element())
    }

    /// The user turned full screen on or off in the player. Whoever observes
    /// this global shows it.
    pub fn set_full_screen(on: bool, cx: &mut App) {
        if let Some(c) = &mut cx.global_mut::<Self>().current {
            c.full_screen = on && c.player.is_some();
        }
        cx.refresh_windows();
    }

    /// Puts the player back in its card.
    pub fn leave_full_screen(cx: &mut App) {
        let current = cx.global::<Self>().current.as_ref();
        if let Some(player) = current.and_then(|c| c.player.as_ref()) {
            player.leave_full_screen();
        }
        Self::set_full_screen(false, cx);
    }

    /// Closes the player, or gives up opening it.
    pub fn close(cx: &mut App) {
        if !cx.has_global::<Self>() {
            return;
        }
        if let Some(current) = cx.global_mut::<Self>().current.take() {
            // The task may be the caller: it ends once it returns.
            cx.defer(move |_| drop(current));
            cx.refresh_windows();
        }
    }

    fn on_screen(cx: &App) -> bool {
        cx.global::<Self>()
            .current
            .as_ref()
            .and_then(|c| c.player.as_ref())
            .is_some_and(|p| p.on_screen())
    }
}
