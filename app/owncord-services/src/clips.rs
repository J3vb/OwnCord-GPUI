//! Audio clips in messages (UI-19, D-156): one clip plays at a time. A
//! click on play fetches and decodes the file on the tokio runtime, then
//! plays it on the default output; playing another clip stops the first
//! and cancels a load still running. The card redraws its time and seek
//! bar while the clip plays. A clip paused or ended for [`IDLE_CLOSE`]
//! closes its output (play opens it again), after [`REST_AFTER`] its sound
//! leaves the memory (play loads it again and goes on from its place), and a
//! session that ends stops its clip and forgets it.
//!
//! A clip ends with the last list that shows its conversation, and with its
//! message: nothing would be left to stop it with ([`Clips::follow_rows`]).
//!
//! A video is a clip with pictures ([`video`], D-703).

mod follow;
mod loudness;
mod posters;
mod still;
pub mod video;
mod voice;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use owncord_bridge::Tokio;
use owncord_client::clips::{
    self, AudioOut, AudioStream, ClipFetch, LoadJob, Playhead, Sound, Speed,
};
use owncord_client::types::{Attachment, ChannelId, MessageId, SessionId};
use owncord_client::videos::Showing;
use owncord_viewmodel::files::is_video;

pub use posters::{PosterView, Posters, init_videos};
pub use still::Rest;
use video::Film;
pub use voice::VoiceView;
use voice::{Mark, tune};

/// How long a paused or ended clip keeps its output open.
pub const IDLE_CLOSE: Duration = Duration::from_secs(5);

/// How long a paused or ended clip stays in memory.
pub const REST_AFTER: Duration = Duration::from_secs(5 * 60);

type ClipKey = (SessionId, Arc<str>);

/// The message a clip is played in, and the conversation of the list that
/// shows it.
pub type ClipPlace = (ChannelId, MessageId);

/// A clip as its card shows it.
#[derive(Clone)]
pub enum ClipView {
    /// Not loaded.
    Idle,
    /// Fetching and decoding; again, for one that has a rest.
    Loading(Option<Rest>),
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
    /// Dropping the job cancels the load.
    Loading {
        _job: Job,
        /// Where it goes on from when it was loaded before.
        rest: Option<Rest>,
    },
    Active {
        what: Played,
        head: Arc<Playhead>,
        /// The open output; `None` once closed after [`IDLE_CLOSE`].
        stream: Option<Box<dyn AudioStream>>,
    },
    /// Still for [`REST_AFTER`]: its card stays as it was, without the sound.
    Resting(Rest),
}

/// A load. Dropping it cancels that.
#[expect(dead_code, reason = "held for their drops")]
enum Job {
    Clip(LoadJob),
    Video(Task<()>),
}

/// What the output plays.
enum Played {
    Clip {
        clip: Sound,
        /// The clip at its speed.
        sound: Sound,
        speed: Speed,
        /// The clip is being made for another speed.
        tuning: bool,
    },
    Video(Arc<Showing>),
}

impl Played {
    fn length(&self) -> Duration {
        match self {
            Self::Clip { clip, .. } => clip.duration(),
            Self::Video(showing) => showing.length(),
        }
    }

    fn start(&self, head: &Arc<Playhead>, out: &dyn AudioOut) -> Box<dyn AudioStream> {
        match self {
            Self::Clip { sound, .. } => out.start(sound.fill(Arc::clone(head))),
            Self::Video(showing) => showing.start(out),
        }
    }
}

struct Current {
    key: ClipKey,
    /// `None` when it plays outside a list of messages.
    place: Option<ClipPlace>,
    generation: u64,
    now: Now,
    /// The pictures, when it is a video.
    film: Option<Film>,
}

/// The clip that plays and the clips that failed.
#[derive(Default)]
pub struct ClipPlayer {
    current: Option<Current>,
    /// The videos another clip took over from: each keeps its place and the
    /// picture that shows it.
    left: HashMap<ClipKey, Current>,
    /// The clips that failed; one that rested before keeps its place.
    failed: HashMap<ClipKey, Option<Rest>>,
    marks: HashMap<ClipKey, Mark>,
    /// The conversations on screen, and how many lists show each.
    shown: HashMap<(SessionId, ChannelId), usize>,
    generation: u64,
    muted: bool,
    /// How loud they play while they are not muted, above 0 to 1.
    volume: f32,
    ticker: Option<Task<()>>,
}

impl ClipPlayer {
    fn view(&self, key: &ClipKey) -> ClipView {
        match self.found(key) {
            Some(c) => match &c.now {
                Now::Loading { rest, .. } => ClipView::Loading(rest.clone()),
                Now::Active { head, what, .. } => ClipView::Active {
                    head: Arc::clone(head),
                    length: what.length(),
                },
                Now::Resting(Rest { head, length }) => ClipView::Active {
                    head: Arc::clone(head),
                    length: *length,
                },
            },
            None if self.failed.contains_key(key) => ClipView::Failed,
            None => ClipView::Idle,
        }
    }

    /// The clip `key` while it plays, rests or loads.
    fn found(&self, key: &ClipKey) -> Option<&Current> {
        let current = self.current.as_ref().filter(|c| c.key == *key);
        current.or_else(|| self.left.get(key))
    }

    /// Whether a clip's output is open (for tests and diagnostics).
    pub fn output_open(&self) -> bool {
        matches!(
            &self.current,
            Some(Current {
                now: Now::Active {
                    stream: Some(_),
                    ..
                },
                ..
            })
        )
    }

    /// Stops the current clip: silenced first, then its output closes or
    /// its load is cancelled as it drops. A video stays at its place.
    fn stop(&mut self, cx: &mut App) {
        self.ticker = None;
        let Some(mut current) = self.current.take() else {
            return;
        };
        if let Now::Active { head, .. } | Now::Resting(Rest { head, .. }) = &current.now {
            head.pause();
            if let Some(mark) = self.marks.get_mut(&current.key) {
                mark.at = place(head);
            }
        }
        if let Some(film) = &mut current.film
            && let Some(rest) = current.now.rest()
        {
            film.rest(cx);
            film.full = false;
            current.now = Now::Resting(rest);
            self.left.insert(current.key.clone(), current);
            self.trim_left(cx);
        }
    }

    /// Stops the current clip for `key`, which loads by `job`; `film` when it
    /// is a video. What it is told apart by from the ones before and after.
    fn begin(
        &mut self,
        key: ClipKey,
        place: Option<ClipPlace>,
        job: Job,
        film: Option<Film>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let rest = self.rest(&key);
        self.left.remove(&key);
        self.stop(cx);
        self.left.remove(&key);
        self.failed.remove(&key);
        self.generation = self.generation.wrapping_add(1);
        self.current = Some(Current {
            key,
            place,
            generation: self.generation,
            now: Now::Loading { _job: job, rest },
            film,
        });
        cx.notify();
        self.generation
    }

    /// `job` is how the current clip loads.
    fn keep(&mut self, job: Job) {
        if let Some(Current {
            now: Now::Loading { _job, .. },
            ..
        }) = &mut self.current
        {
            *_job = job;
        }
    }

    fn is_current(&self, generation: u64) -> bool {
        (self.current.as_ref()).is_some_and(|c| c.generation == generation)
    }

    /// The current clip is now `what`, steered by `head`: from its mark when
    /// it just loaded, else from where it was.
    fn put(
        &mut self,
        what: Played,
        head: Arc<Playhead>,
        out: &dyn AudioOut,
        cx: &mut Context<Self>,
    ) {
        if let Some(current) = &self.current {
            self.sound(&current.key, &head);
        }
        let Some(current) = &mut self.current else {
            return;
        };
        let (at, play) = match &current.now {
            Now::Active { head, .. } | Now::Resting(Rest { head, .. }) => {
                (place(head), head.is_playing())
            }
            Now::Loading { rest, .. } => {
                let at = rest.as_ref().map_or(0., |r| place(&r.head));
                (self.marks.get(&current.key).map_or(at, |m| m.at), true)
            }
        };
        if at > 0. {
            head.seek_to(at);
        }
        current.now = Now::Active {
            what,
            head,
            stream: None,
        };
        if play {
            self.open(out, cx);
        } else {
            self.tick(cx);
        }
        cx.notify();
    }

    /// Opens the output for the active clip and plays it.
    fn open(&mut self, out: &dyn AudioOut, cx: &mut Context<Self>) {
        let Some(Current {
            now: Now::Active {
                what, head, stream, ..
            },
            ..
        }) = &mut self.current
        else {
            return;
        };
        head.play();
        if stream.is_none() {
            *stream = Some(what.start(head, out));
        }
        self.tick(cx);
    }
}

/// How far along `head` is; at the end the next play starts over.
fn place(head: &Playhead) -> f32 {
    let at = head.fraction();
    if at >= 1. && !head.is_playing() {
        0.
    } else {
        at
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
    let player = cx.new(|_| ClipPlayer {
        volume: 1.,
        ..ClipPlayer::default()
    });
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

    /// Play or pause: loads and plays `attachment` of the message at `place`
    /// (stopping any other clip), pauses it while it plays, plays it on while
    /// paused. Nothing while it loads.
    pub fn toggle(
        session: SessionId,
        attachment: &Attachment,
        place: Option<ClipPlace>,
        cx: &mut App,
    ) {
        let Some(c) = cx.try_global::<Self>().cloned() else {
            return;
        };
        let key: ClipKey = (session, Arc::from(attachment.id.as_str()));
        match c.player.read(cx).view(&key) {
            ClipView::Loading(_) => {}
            ClipView::Active { head, .. } if head.is_playing() => {
                head.pause();
                c.player.update(cx, |_, cx| cx.notify());
            }
            ClipView::Active { .. } if c.player.read(cx).has_in_memory(&key) => {
                c.player.update(cx, |p, cx| {
                    p.open(c.out.as_ref(), cx);
                    cx.notify();
                });
            }
            ClipView::Active { .. } | ClipView::Idle | ClipView::Failed => {
                // A voice message can look like one by its type.
                if is_video(attachment) && clips::voice_clip(attachment).is_none() {
                    Self::load_video(&c, key, attachment, place, cx);
                } else {
                    Self::load(&c, key, attachment, place, cx);
                }
            }
        }
    }

    fn load(
        c: &Self,
        key: ClipKey,
        attachment: &Attachment,
        place: Option<ClipPlace>,
        cx: &mut App,
    ) {
        let Some(runtime) = cx.try_global::<Tokio>().and_then(|t| t.0.handle()) else {
            return;
        };
        let (job, task) = clips::start_load(
            &runtime,
            Arc::clone(&c.fetch),
            key.0,
            attachment.id.clone(),
            clips::extension(&attachment.filename),
        );
        let voice = clips::voice_clip(attachment).is_some();
        let generation = c.player.update(cx, |p, cx| {
            if voice {
                p.marks.entry(key.clone()).or_default();
            }
            p.begin(key.clone(), place, Job::Clip(job), None, cx)
        });
        let out = Arc::clone(&c.out);
        let player = c.player.downgrade();
        cx.spawn(async move |cx| {
            if let Some(clip) = task.await.ok().and_then(Result::ok) {
                return tune(player, clip, generation, out, cx).await;
            }
            drop(player.update(cx, |p, cx| {
                // A newer click owns the player now.
                if p.is_current(generation) {
                    let rest = p.rest(&key);
                    p.current = None;
                    p.failed.insert(key, rest);
                    cx.notify();
                }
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
}
