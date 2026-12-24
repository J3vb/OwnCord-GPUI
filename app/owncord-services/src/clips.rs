//! Audio clips in messages (UI-19, D-156): one clip plays at a time. A
//! click on play fetches and decodes the file on the tokio runtime, then
//! plays it on the default output; playing another clip stops the first
//! and cancels a load still running. The card redraws its time and seek
//! bar while the clip plays. A clip paused or ended for [`IDLE_CLOSE`]
//! closes its output (play opens it again), after [`REST_AFTER`] its sound
//! leaves the memory (play loads it again and goes on from its place), and a
//! session that ends stops its clip and forgets it.
//!
//! A voice message (UI-102) also plays at 1.5x and 2x, and keeps its speed
//! and its place while another clip plays ([`VoiceView`]).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, AsyncApp, Context, Entity, Global, Task};
use owncord_bridge::Tokio;
use owncord_client::clips::{
    self, AudioOut, AudioStream, ClipFetch, LoadJob, Playhead, Sound, Speed, at_speed,
};
use owncord_client::types::{Attachment, SessionId};

mod still;

pub use still::Rest;

/// How long a paused or ended clip keeps its output open.
pub const IDLE_CLOSE: Duration = Duration::from_secs(5);

/// How long a paused or ended clip stays in memory.
pub const REST_AFTER: Duration = Duration::from_secs(5 * 60);

type ClipKey = (SessionId, Arc<str>);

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
        _job: LoadJob,
        /// Where it goes on from when it was loaded before.
        rest: Option<Rest>,
    },
    Active {
        clip: Sound,
        /// The clip at its speed: what the output plays.
        sound: Sound,
        head: Arc<Playhead>,
        /// The open output; `None` once closed after [`IDLE_CLOSE`].
        stream: Option<Box<dyn AudioStream>>,
    },
    /// Still for [`REST_AFTER`]: its card stays as it was, without the sound.
    Resting(Rest),
}

/// A voice message as its card shows it.
#[derive(Clone)]
pub struct VoiceView {
    /// Loaded or not.
    pub state: ClipView,
    /// How far along it is, 0 to 1.
    pub at: f32,
    /// How fast it plays.
    pub speed: Speed,
}

/// What is kept of a voice message the user touched.
#[derive(Clone, Copy, Default)]
struct Mark {
    at: f32,
    speed: Speed,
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
    /// The clips that failed; one that rested before keeps its place.
    failed: HashMap<ClipKey, Option<Rest>>,
    marks: HashMap<ClipKey, Mark>,
    generation: u64,
    muted: bool,
    /// How loud they play while they are not muted, above 0 to 1.
    volume: f32,
    ticker: Option<Task<()>>,
}

impl ClipPlayer {
    fn view(&self, key: &ClipKey) -> ClipView {
        match &self.current {
            Some(c) if c.key == *key => match &c.now {
                Now::Loading { rest, .. } => ClipView::Loading(rest.clone()),
                Now::Active { head, clip, .. } => ClipView::Active {
                    head: Arc::clone(head),
                    length: clip.duration(),
                },
                Now::Resting(Rest { head, length }) => ClipView::Active {
                    head: Arc::clone(head),
                    length: *length,
                },
            },
            _ if self.failed.contains_key(key) => ClipView::Failed,
            _ => ClipView::Idle,
        }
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
    /// its load is cancelled as it drops.
    fn stop(&mut self) {
        if let Some(Current {
            key,
            now: Now::Active { head, .. } | Now::Resting(Rest { head, .. }),
            ..
        }) = &self.current
        {
            head.pause();
            if let Some(mark) = self.marks.get_mut(key) {
                mark.at = place(head);
            }
        }
        self.current = None;
        self.ticker = None;
    }

    fn is_current(&self, generation: u64) -> bool {
        (self.current.as_ref()).is_some_and(|c| c.generation == generation)
    }

    /// The current clip is now `clip`, played as `sound`: from its mark when
    /// it just loaded, else from where it was.
    fn put(&mut self, clip: Sound, sound: Sound, out: &dyn AudioOut, cx: &mut Context<Self>) {
        let head = Arc::new(sound.playhead());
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
            clip,
            sound,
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
            now:
                Now::Active {
                    sound,
                    head,
                    stream,
                    ..
                },
            ..
        }) = &mut self.current
        else {
            return;
        };
        head.play();
        if stream.is_none() {
            *stream = Some(out.start(sound.fill(Arc::clone(head))));
        }
        self.tick(cx);
    }

    /// Plays `head` as loud as the user set clips. A voice message plays at
    /// full volume: its card has no control to turn the sound back on.
    fn sound(&self, key: &ClipKey, head: &Playhead) {
        if !self.marks.contains_key(key) {
            head.set_muted(self.muted);
            head.set_volume(self.volume);
        }
    }

    /// The user changed how loud clips play.
    fn sound_changed(&self, cx: &mut Context<Self>) {
        if let Some(Current {
            key,
            now: Now::Active { head, .. },
            ..
        }) = &self.current
        {
            self.sound(key, head);
        }
        cx.notify();
    }

    fn end_session(&mut self, session: SessionId) {
        if self.current.as_ref().is_some_and(|c| c.key.0 == session) {
            self.stop();
        }
        self.failed.retain(|k, _| k.0 != session);
        self.marks.retain(|k, _| k.0 != session);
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

/// Makes the sound of `clip` at the speed its mark asks for, again when that
/// changes meanwhile, and puts it in place. Nothing once a newer click owns
/// the player.
async fn tune(
    player: gpui::WeakEntity<ClipPlayer>,
    clip: Sound,
    generation: u64,
    out: Arc<dyn AudioOut>,
    cx: &mut AsyncApp,
) {
    let mut sound = clip.clone();
    let mut made = Speed::Normal;
    loop {
        let wanted = player.update(cx, |p, cx| {
            let key = p.is_current(generation).then_some(&p.current)?.as_ref()?;
            let speed = p.marks.get(&key.key).map_or(Speed::Normal, |m| m.speed);
            if speed == made {
                p.put(clip.clone(), sound.clone(), out.as_ref(), cx);
                return None;
            }
            Some(speed)
        });
        let Ok(Some(speed)) = wanted else {
            return;
        };
        let from = clip.clone();
        let work = cx
            .background_executor()
            .spawn(async move { at_speed(&from, speed) });
        sound = work.await.unwrap_or_else(|| clip.clone());
        made = speed;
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

    /// Voice message `id` of `session` as its card shows it.
    pub fn voice(session: SessionId, id: &str, cx: &App) -> VoiceView {
        let key: ClipKey = (session, Arc::from(id));
        let Some(clips) = cx.try_global::<Self>() else {
            return VoiceView {
                state: ClipView::Idle,
                at: 0.,
                speed: Speed::Normal,
            };
        };
        let player = clips.player.read(cx);
        let mark = player.marks.get(&key).copied().unwrap_or_default();
        let state = player.view(&key);
        VoiceView {
            at: match &state {
                ClipView::Active { head, .. } => place(head),
                _ => mark.at,
            },
            state,
            speed: mark.speed,
        }
    }

    /// Moves voice message `id` of `session` to `fraction` (0 to 1), loaded
    /// or not: it plays on from there.
    pub fn seek_voice(session: SessionId, id: &str, fraction: f32, cx: &mut App) {
        let Some(player) = Self::player(cx) else {
            return;
        };
        let at = fraction.clamp(0., 1.);
        player.update(cx, |p, cx| {
            p.marks.entry((session, Arc::from(id))).or_default().at = at;
            cx.notify();
        });
        Self::seek(session, id, at, cx);
    }

    /// The next speed for voice message `id` of `session`, also while it
    /// plays.
    pub fn next_speed(session: SessionId, id: &str, cx: &mut App) {
        let Some(c) = cx.try_global::<Self>().cloned() else {
            return;
        };
        let key: ClipKey = (session, Arc::from(id));
        let playing = c.player.update(cx, |p, cx| {
            cx.notify();
            let mark = p.marks.entry(key.clone()).or_default();
            mark.speed = mark.speed.next();
            match &p.current {
                Some(Current {
                    key: k,
                    generation,
                    now: Now::Active { clip, .. },
                }) if *k == key => Some((clip.clone(), *generation)),
                // A load looks at the mark when it is done.
                _ => None,
            }
        });
        if let Some((clip, generation)) = playing {
            let player = c.player.downgrade();
            cx.spawn(async move |cx| tune(player, clip, generation, c.out, cx).await)
                .detach();
        }
    }

    /// Whether new and playing clips are muted.
    pub fn muted(cx: &App) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|c| c.player.read(cx).muted)
    }

    /// What to call when a session ends: its clip stops and its failures
    /// are forgotten. Runs later on the UI thread, so it may be called
    /// while the app is borrowed.
    pub fn session_ender(cx: &App) -> impl Fn(SessionId) + use<> {
        let app = cx.to_async();
        move |session| {
            app.spawn(async move |cx| {
                cx.update(|cx| {
                    if let Some(player) = Self::player(cx) {
                        player.update(cx, |p, cx| {
                            p.end_session(session);
                            cx.notify();
                        });
                    }
                });
            })
            .detach();
        }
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
            ClipView::Loading(_) => {}
            ClipView::Active { head, .. } if head.is_playing() => {
                head.pause();
                c.player.update(cx, |_, cx| cx.notify());
            }
            ClipView::Active { .. } if c.player.read(cx).in_memory() => {
                c.player.update(cx, |p, cx| {
                    p.open(c.out.as_ref(), cx);
                    cx.notify();
                });
            }
            ClipView::Active { .. } | ClipView::Idle | ClipView::Failed => {
                Self::load(&c, key, attachment, cx);
            }
        }
    }

    fn load(c: &Self, key: ClipKey, attachment: &Attachment, cx: &mut App) {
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
            let rest = p.rest(&key);
            p.stop();
            if voice {
                p.marks.entry(key.clone()).or_default();
            }
            p.failed.remove(&key);
            p.generation = p.generation.wrapping_add(1);
            p.current = Some(Current {
                key: key.clone(),
                generation: p.generation,
                now: Now::Loading { _job: job, rest },
            });
            cx.notify();
            p.generation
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

    /// Turns clip sound off or on, for the playing clip and the next ones.
    pub fn toggle_mute(cx: &mut App) {
        let Some(player) = Self::player(cx) else {
            return;
        };
        player.update(cx, |p, cx| {
            p.muted = !p.muted;
            p.sound_changed(cx);
        });
    }

    /// How loud clips play, 0 to 1; 0 while they are muted.
    pub fn volume(cx: &App) -> f32 {
        cx.try_global::<Self>().map_or(1., |c| {
            let p = c.player.read(cx);
            if p.muted { 0. } else { p.volume }
        })
    }

    /// Plays clips at `volume`, 0 to 1, the playing one and the next ones,
    /// until the app quits. Zero mutes, and the sound comes back as loud as
    /// it was; anything else ends a mute.
    pub fn set_volume(volume: f32, cx: &mut App) {
        let Some(player) = Self::player(cx) else {
            return;
        };
        player.update(cx, |p, cx| {
            p.muted = volume <= 0.;
            if !p.muted {
                p.volume = volume.min(1.);
            }
            p.sound_changed(cx);
        });
    }
}
