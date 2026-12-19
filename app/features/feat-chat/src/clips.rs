//! Audio clips in messages (UI-19, D-156): one clip plays at a time. A
//! click on play fetches and decodes the file on the tokio runtime, then
//! plays it on the default output; playing another clip stops the first.
//! The card redraws its time and seek bar while the clip plays.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use owncord_bridge::Tokio;
use owncord_client::clips::{self, AudioOut, AudioStream, ClipFetch, Playhead};
use owncord_client::types::{Attachment, SessionId};

/// How often a playing clip's card redraws.
const TICK: Duration = Duration::from_millis(250);

type ClipKey = (SessionId, Arc<str>);

/// A clip as its card shows it.
#[derive(Clone)]
pub enum ClipView {
    /// Not loaded.
    Idle,
    /// Fetching and decoding.
    Loading,
    /// The last try failed (fetch, format or device).
    Failed,
    /// Loaded: playing or paused.
    Active {
        /// Position, play state and mute.
        head: Arc<Playhead>,
        /// The clip's length.
        length: Duration,
    },
}

enum Now {
    Loading,
    Active {
        head: Arc<Playhead>,
        length: Duration,
        stream: Box<dyn AudioStream>,
    },
}

struct Current {
    key: ClipKey,
    generation: u64,
    now: Now,
}

/// The clip that plays and the clips that failed.
#[derive(Default)]
pub struct ClipPlayer {
    current: Option<Current>,
    failed: HashSet<ClipKey>,
    generation: u64,
    muted: bool,
    ticker: Option<Task<()>>,
}

impl ClipPlayer {
    fn view(&self, key: &ClipKey) -> ClipView {
        match &self.current {
            Some(c) if c.key == *key => match &c.now {
                Now::Loading => ClipView::Loading,
                Now::Active { head, length, .. } => ClipView::Active {
                    head: Arc::clone(head),
                    length: *length,
                },
            },
            _ if self.failed.contains(key) => ClipView::Failed,
            _ => ClipView::Idle,
        }
    }

    /// Stops the current clip (its stream closes) and forgets it.
    fn stop(&mut self) {
        self.current = None;
        self.ticker = None;
    }

    /// Redraws while the clip plays; stops itself when the clip ends or its
    /// device fails.
    fn tick(&mut self, cx: &mut Context<Self>) {
        let timer = cx.background_executor().clone();
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                timer.timer(TICK).await;
                let go_on = this.update(cx, |p, cx| {
                    cx.notify();
                    let Some(Current {
                        key,
                        now: Now::Active { head, stream, .. },
                        ..
                    }) = &p.current
                    else {
                        return false;
                    };
                    if stream.failed() {
                        let key = key.clone();
                        p.current = None;
                        p.failed.insert(key);
                        return false;
                    }
                    head.is_playing()
                });
                if !matches!(go_on, Ok(true)) {
                    break;
                }
            }
        }));
    }
}

/// The app's clip player.
#[derive(Clone)]
pub struct Clips {
    fetch: Arc<dyn ClipFetch>,
    out: Arc<dyn AudioOut>,
    player: Entity<ClipPlayer>,
}

impl Global for Clips {}

/// Starts the clip player; without it (or a tokio runtime) the play buttons
/// do nothing.
pub fn init_clips(fetch: Arc<dyn ClipFetch>, out: Arc<dyn AudioOut>, cx: &mut App) {
    let player = cx.new(|_| ClipPlayer::default());
    cx.set_global(Clips { fetch, out, player });
}

impl Clips {
    /// The player to observe, if clips play.
    pub fn player(cx: &App) -> Option<Entity<ClipPlayer>> {
        cx.try_global::<Self>().map(|c| c.player.clone())
    }

    /// Attachment `id` of `session` as its card shows it.
    pub fn state(session: SessionId, id: &str, cx: &App) -> ClipView {
        cx.try_global::<Self>().map_or(ClipView::Idle, |c| {
            c.player.read(cx).view(&(session, Arc::from(id)))
        })
    }

    /// Whether new and playing clips are muted.
    pub fn muted(cx: &App) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|c| c.player.read(cx).muted)
    }

    /// Play or pause: loads and plays `attachment` (stopping any other
    /// clip), pauses it while it plays, plays it on while paused. Nothing
    /// while it loads.
    pub fn toggle(session: SessionId, attachment: &Attachment, cx: &mut App) {
        let Some(c) = cx.try_global::<Self>().cloned() else {
            return;
        };
        let key: ClipKey = (session, Arc::from(attachment.id.as_str()));
        match c.player.read(cx).view(&key) {
            ClipView::Loading => {}
            ClipView::Active { head, .. } => {
                if head.is_playing() {
                    head.pause();
                    c.player.update(cx, |_, cx| cx.notify());
                } else {
                    head.play();
                    c.player.update(cx, |p, cx| {
                        p.tick(cx);
                        cx.notify();
                    });
                }
            }
            ClipView::Idle | ClipView::Failed => {
                Self::load(&c, key, attachment, cx);
            }
        }
    }

    fn load(c: &Self, key: ClipKey, attachment: &Attachment, cx: &mut App) {
        let Some(handle) = cx.try_global::<Tokio>().and_then(|t| t.0.handle()) else {
            return;
        };
        let generation = c.player.update(cx, |p, cx| {
            p.stop();
            p.failed.remove(&key);
            p.generation = p.generation.wrapping_add(1);
            p.current = Some(Current {
                key: key.clone(),
                generation: p.generation,
                now: Now::Loading,
            });
            cx.notify();
            p.generation
        });
        let job = handle.spawn(clips::load(
            Arc::clone(&c.fetch),
            key.0,
            attachment.id.clone(),
            clips::extension(&attachment.filename),
        ));
        let out = Arc::clone(&c.out);
        let player = c.player.downgrade();
        cx.spawn(async move |cx| {
            let loaded = job.await.ok().and_then(Result::ok);
            drop(player.update(cx, |p, cx| {
                // A newer click owns the player now: this clip is dropped.
                if p.current
                    .as_ref()
                    .is_none_or(|c| c.generation != generation)
                {
                    return;
                }
                match loaded {
                    Some(clip) => {
                        let clip = Arc::new(clip);
                        let head = Arc::new(Playhead::new(&clip));
                        head.set_muted(p.muted);
                        head.play();
                        let stream =
                            out.start(Box::new(clips::fill(Arc::clone(&clip), Arc::clone(&head))));
                        p.current = Some(Current {
                            key,
                            generation,
                            now: Now::Active {
                                head,
                                length: clip.duration(),
                                stream,
                            },
                        });
                        p.tick(cx);
                    }
                    None => {
                        p.current = None;
                        p.failed.insert(key);
                    }
                }
                cx.notify();
            }));
        })
        .detach();
    }

    /// Jumps the active clip `id` of `session` to `fraction` (0 to 1).
    pub fn seek(session: SessionId, id: &str, fraction: f32, cx: &mut App) {
        if let ClipView::Active { head, .. } = Self::state(session, id, cx) {
            head.seek_to(fraction);
            if let Some(player) = Self::player(cx) {
                player.update(cx, |_, cx| cx.notify());
            }
        }
    }

    /// Turns clip sound off or on, for the playing clip and the next ones.
    pub fn toggle_mute(cx: &mut App) {
        let Some(player) = Self::player(cx) else {
            return;
        };
        player.update(cx, |p, cx| {
            p.muted = !p.muted;
            if let Some(Current {
                now: Now::Active { head, .. },
                ..
            }) = &p.current
            {
                head.set_muted(p.muted);
            }
            cx.notify();
        });
    }
}
